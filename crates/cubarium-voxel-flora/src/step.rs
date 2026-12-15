//! One tick of the plant layer: the `design/ecology-v1-contract.md` §4 plant model with
//! light from the terrain's own geometry and water from the core's pore store.
//!
//! # Order within a tick
//!
//! 1. **Terrain.** A site whose support face is no longer a support — buried, dug out,
//!    turned to air — loses its stand and its ground, booked as `removed_*_out`.
//! 2. **Sky cache.** Dropped whole when `VoxelView::terrain_version` moved, refilled
//!    lazily per site.
//! 3. **Drowning.** A stand standing in water deeper than its species tolerates dies the
//!    §4.7 death.
//! 4. **Light**, from one snapshot of every stand's pre-tick crown: nothing a stand
//!    grows this tick shades anything this tick.
//! 5. **Water.** Every stand's demand per voxel is collected first; then each voxel
//!    contributes exactly **one** entry to `World::withdraw_pores` and the accepted
//!    volume is split among its demanders proportional to demand. `μ` for income is the
//!    one read taken before any withdrawal: a stand that got less than it asked for does
//!    not get a second read. The root box's **saturated fraction** comes off the same
//!    one read, for step 6's aeration stress. On the overlapped tick
//!    ([`crate::Flora::step_planned`]) the withdrawals are planned against a read copy and
//!    applied at the barrier ([`crate::Flora::settle_drink`]), each bounded by the
//!    cell's drinkable share after the same tick's water; the core draws from its shared
//!    soil bucket (or the aquifer for saturated rows). The shortfall comes off the
//!    observational `water_m3` / `drank_m3` of whoever asked.
//! 5b. **Substrate**, for the saprotrophs only, and on the same shape as the water: every
//!    saprotroph's demand on every dead-wood pool of its **mycelium box** is collected
//!    first, then each pool is drawn on **once** for the total and what it gave up is split
//!    among its demanders proportional to demand. So two fungi on one log share it rather
//!    than the earlier site taking its fill first, exactly as two stands' roots share a
//!    soil voxel. `μ` from step 5 multiplies the demand, so a drying log starves the
//!    fungus. See [`feed`].
//! 6. **Per stand**, in site order: §4.1–4.4 income, maintenance and growth, §4.5
//!    senescence, §4.6 dieback, §4.7 death. These three subphases are purely local once
//!    light and water are in hand, so running them per stand in one pass is the same
//!    arithmetic as three passes over every stand — and chunks of stands run side by side,
//!    each stand's ledger lines folded afterwards in site order, so the ledger adds the
//!    same numbers in the same order (`grow`).
//! 7. **Decomposition** (§5), on the stocks the site held *before* this tick: litter,
//!    dead wood and carrion respire their organic matter out of the system and release
//!    their mineral to the site's pool at the same fraction; each pool's energy leaves as
//!    heat at its own current density.
//!    Then, on steps crossing whole simulated seconds, **glassfilm** (`film.rs`), with
//!    one update covering those seconds: growth from light on
//!    the site's mineral, upkeep, death to the site's own litter where dry or too deep,
//!    and spread to less-filmed wet neighbours. Its sky and canopy are read in step 4.
//! 8. **The seed bank** (`seeds.rs`). A bank holds **whole seeds**, and a banked site is
//!    tested only on its own slow, staggered check (every 30 s) and on the tick a shower
//!    ends: a lottery among the species with at least one seed that pass the predicate,
//!    weighted by seeds. By default the winner arms the site and spends one seed at
//!    the next check if it still passes; `sprout_after_arming = false` sprouts at once.
//!    This runs *after* the deaths of step 6, so a gap opened this tick can be recruited
//!    into at the site's later checks. The same check
//!    then kills whole seeds by attrition (to litter) and sends a bin past its species'
//!    `seed_max_age_s` to litter whole.
//! 9. **Propagules** (§4.8, `seeds.rs`): read-only targets are planned in parallel, then
//!    donors commit in order; substrate-sensitive targets are read during that sweep. A
//!    whole package is either a **runner** daughter on a free neighbouring face (the
//!    species' `clonal_share`) or one seed, landed by the species' [`crate::Dispersal`]
//!    mode into the arrival bin whose window covers this tick.
//!
//! The grazing defences relax after step 5 and before step 5b: nothing earlier reads
//! them.
//!
//! **The step in parts** (`PlantStep`): steps 1–3 and the vines' drink wants are the
//! **prep**, which writes the layer; steps 4 and 5's reads and plan are the **reads**,
//! which read the layer through `&Flora` and write only the step (it carries the sky cache
//! and the drink scratch meanwhile); the drink's withdrawal and credits **close** it; the
//! rest is the **finish**. The overlapped schedule runs the reads beside the animals'
//! read side, so on a plant tick the animals sense the stands as the previous step left
//! them, less what this step's prep removed.
//!
//! Still absent: downhill transport of litter (3f) and
//! nutrient diffusion (3g).
//!
//! # Transfers, which happen between ticks
//!
//! A consumer's withdrawals and deposits ([`crate::Flora::take_foliage`] and friends,
//! [`crate::Flora::deposit`]) are **not** phases of this tick: they are applied between
//! ticks, like [`crate::Command`]s. The snapshot in step 7 is taken as the first thing
//! `step` does, so material deposited during the inter-tick before this one is in the
//! snapshot and decomposes in this tick, while anything this tick's own senescence,
//! dieback or death deposits waits for the next — one rule, and the same one for a plant
//! and for a corpse. A withdrawal has no phase at all: it lowers the stock it reads, and
//! the next tick's income and decomposition simply see less of it.
//!
//! **What waits is the organic throughput, and not every currency**. The
//! snapshot stores organic *amounts*, and [`decompose_pool`] then takes the mineral and the
//! energy at the pool's **current** density, so material parcels are not age-isolated:
//! one old unit holding no mineral plus one unit shed inside the tick holding one, at a
//! decomposition step of half the old stock, releases `1.0 · 0.5/2.0` = **0.25 of mineral
//! immediately**. That is the inherited well-mixed-pool rule, it conserves every currency
//! exactly, and it is pinned by
//! `tests/it/glowcap.rs::decomposition_delays_organic_matter_and_not_the_mineral_of_a_mixed_pool`
//! rather than changed.
//!
//! Dead wood keeps its energy, per §5: `e_v` per unit of it goes into
//! `Ground::dead_wood_energy` when the wood diebacks or the stand dies, and leaves as
//! heat only as the wood decomposes, at the stock's current density. A standing dead
//! trunk is energy-dense and unavailable, which is the point of it being its own stock.
//!
//! # A saprotroph's income
//!
//! A [`crate::Trophic::Saprotroph`] stand runs every rule above except one: its income is
//! not light. It withdraws organic matter from the **dead-wood and litter** pools of its
//! mycelium box (step 5b), keeps `substrate_yield` of it as income and respires the rest
//! at once, and the mineral that came with the substrate is netted against what its new
//! tissue actually needs. Both pools, one rate: the substrate a fungus eats is the sum of
//! the two, and the same `substrate_uptake_per_s` and `establish_substrate_min` apply to
//! it. Carrion is not in that sum. Nothing about that crosses the layer's boundary: the organic matter was already
//! in the system, in the log or in the leaf fall, so it is **not** `fixed_in` and the
//! withdrawal is **not** `consumed_*_out` — those name material a consumer *outside* this
//! layer took, and a glowcap is a stand inside it. A litter-shredding animal's
//! [`crate::Flora::take_litter`] **is** `consumed_*_out`, off the very same pool, which is
//! how the two ledgers stay apart while the two eaters share one stock. What the ledger gains is a per-species diagnostic flux,
//! [`FloraLedger::substrate_uptake`], which is a report and not a boundary term, exactly
//! like the three `propagule_*` arrays.
//!
//! # Organic matter and mineral
//!
//! The two are separate currencies (`lib.rs`'s `FloraLedger`). Assimilation creates **organic matter** from light (`fixed_in`); every respiration —
//! maintenance, construction `c_g`, reflush, a capped income's leftover, decomposition —
//! destroys organic matter and books it out (`respired_out`, energy to heat) and moves
//! **no** mineral. Mineral only ever moves between stocks: the site's pool pays
//! `n_tissue` per unit of new tissue, tissue that dies or falls carries its mineral into
//! litter and dead wood, and decomposition hands it back to the pool.
//!
//! A stand's mineral is its own stock and not `n_tissue · O`: respiration takes organic
//! matter and leaves mineral behind. Every transfer out of a stand therefore takes the
//! same *fraction* of its mineral as of its organic matter ([`pull_mineral`]).
//!
//! Every clamp is a `min` against the stock it reads, so nothing here can go negative.

use cubarium_voxel::organism::{Budget, settle_mineral, tissue_funded};
use cubarium_voxel::{DT, Material, Materials, VoxelView, World};
#[cfg(test)]
use cubarium_voxel::Command as WorldCommand;

use crate::layers::shade_share;
use crate::spread::Active;
use crate::{Crop, CropPhase, DeathCause, DeathRecord, Flora, FloraConfig, FloraLedger, Ground, Site, Species, SpeciesConfig, Stand, StandStore, Taken, Trophic};

/// Stream keys, so two draws in one tick cannot be the same draw. One per rule that
/// draws; the seed bank's and dispersal's are drawn in `seeds.rs`.
pub(crate) const DOMAIN_DISPERSAL: u64 = 1;
pub(crate) const DOMAIN_GERMINATION: u64 = 2;
const DOMAIN_FALL: u64 = 3;
/// A lanternberry's rest between crops.
const DOMAIN_FRUIT_REST: u64 = 12;
pub(crate) const DOMAIN_WIND: u64 = 4;
pub(crate) const DOMAIN_SPORES: u64 = 5;
pub(crate) const DOMAIN_WATER: u64 = 6;
pub(crate) const DOMAIN_CLONAL: u64 = 7;
pub(crate) const DOMAIN_RUNNER: u64 = 8;
pub(crate) const DOMAIN_ATTRITION: u64 = 9;
pub(crate) const DOMAIN_OVERTOP: u64 = 10;
/// The burr pass's streams: pickup draws and retention draws.
pub(crate) const DOMAIN_BURR: u64 = 13;
pub(crate) const DOMAIN_BURR_HOLD: u64 = 14;
/// The ground-cover field's streams (GROUNDCOVER-2, [`crate::groundcover_spread`]): a
/// package's runner-or-seed draw, a runner's receiver and its room draw, a seed's
/// establishment draw, and where in a field cell a woody seed lies (`seeds::germinate`).
pub(crate) const DOMAIN_FIELD_CLONAL: u64 = 15;
pub(crate) const DOMAIN_FIELD_RUNNER: u64 = 16;
pub(crate) const DOMAIN_FIELD_ESTABLISH: u64 = 17;
pub(crate) const DOMAIN_FIELD_LANDING: u64 = 18;

pub(crate) use cubarium_voxel::{KeyedRng as Rng, mix};

/// One world tick of the plant layer. `clocked`: on the plant clock
/// ([`FloraConfig::step_every`]), else a plant step of this one tick.
pub(crate) fn step(flora: &mut Flora, world: &mut World, threads: usize, clocked: bool) {
    // A plan an overlapped tick left unsettled is applied first, so the ledger still
    // closes if a host switches schedules between ticks.
    settle_drink(flora, world);
    if let Some((span, act)) = advance(flora, clocked, world) {
        run(flora, Target::Now(world), threads, span, act);
    }
}

/// [`step`] against a read copy: the drink is planned and held for [`settle_drink`].
pub(crate) fn step_planned(flora: &mut Flora, world: &World, threads: usize, clocked: bool) {
    if let Some((span, act)) = advance(flora, clocked, world) {
        run(flora, Target::Planned(world), threads, span, act);
    }
}

/// **The plant clock** ([`FloraConfig::step_every`]). Every world tick moves the
/// counter and clears the tick's observations (receipts and deaths describe one tick);
/// on a plant step's tick it returns how many ticks that step covers. Unclocked, every
/// tick is a plant step of one tick.
///
/// Clocked, the step falls on the world ticks `world_tick` that are multiples of
/// `step_every`: the phase the coarse water keeps ([`cubarium_voxel::World::water_due`]),
/// so with `water_every = step_every` the plant step and the coarse lateral water fall on
/// the same tick and a schedule can run the two long phases side by side. `world_tick` is
/// the world's clock as the caller's water read it. The step still covers every tick
/// since the last one, so its `dt` is exact whatever the phase it started from.
///
/// The counter moves **first**, so that `flora.tick` is the tick this step produces: the
/// one whose state the caller will read when the step returns. Everything dated inside a
/// step — an arrival bin's start, a bin's age, the germination lottery's seed — then uses
/// one clock reading, and a bin's age at the end of the tick it landed in is zero rather
/// than minus one.
fn advance(flora: &mut Flora, clocked: bool, world: &World) -> Option<(u64, Active)> {
    let world_tick = world.tick();
    flora.tick += 1;
    // This tick's delivery receipts start empty: they are **observation and not state**,
    // they describe only the tick that is about to run, and a caller that never reads them
    // must not accumulate them (Astra R10.3, `DeliveryReceipt`).
    flora.deliveries.clear();
    flora.death_log.clear();
    flora.since_step = flora.since_step.saturating_add(1);
    flora.update_schedule(world);
    let crate::spread::Schedule { every, slices, tile } = flora.schedule;
    if !clocked || slices <= 1 {
        // The whole step. A layer that was spread steps whole from its stalest slice; the
        // field's columns of the fresher slices are excused the difference (GC-SLICE-FIX).
        if !flora.slice_since.is_empty() {
            let stalest = flora.slice_since.iter().copied().max().unwrap_or(0);
            flora.since_step = flora.since_step.max(stalest.saturating_add(1));
            let count = flora.since_step;
            owe_reslice(flora, 1, |_, _| count);
            flora.slice_since.clear();
        }
        let due = !clocked || plant_tick(world_tick, every);
        let span = if due { std::mem::take(&mut flora.since_step) } else { flora.since_step };
        flora.field.set_clock(None, &[if due { 0 } else { span }]);
        if !due {
            return None;
        }
        // A plant step moves what the change list cannot name (FAUNA-MAPS M2): it begins afresh
        // here, and again at the step's crown refresh, so nothing read in between trusts it.
        flora.crowns.touched.restart();
        return Some((u64::from(span), Active::all()));
    }
    // PLANT-SPREAD: one slice per tick of the clock, each on its own count. A layer that
    // stepped whole (an older save) last stepped every slice `since_step` ticks ago.
    if flora.slice_since.len() != slices as usize {
        let seed = if flora.slice_since.is_empty() {
            flora.since_step.saturating_sub(1)
        } else {
            // Slices the replaced config's carry did not map (GC-SLICE-FIX: the field's
            // columns keep their own time).
            let stalest = flora.slice_since.iter().copied().max().unwrap_or(0);
            owe_reslice(flora, 0, |_, _| stalest);
            stalest
        };
        flora.slice_since = vec![seed; slices as usize];
    }
    for n in &mut flora.slice_since {
        *n = n.saturating_add(1);
    }
    // The shower's end, noted on the tick it happens: each slice's seed bank reads it.
    let raining = world.view().is_raining();
    if flora.was_raining && !raining {
        flora.shower_end = Some(flora.tick);
    }
    flora.was_raining = raining;
    let wrap = world.config().wrap();
    if !flora.spread_map.as_ref().is_some_and(|m| m.fits(slices, tile, wrap)) {
        flora.spread_map = Some(crate::spread::SliceMap::new(slices, tile, wrap));
    }
    let due = crate::spread::due(world_tick, every, slices);
    let span = due.map(|k| {
        flora.since_step = 0;
        // PLANT-SPREAD C: a slice's step names what it moves (the change list's epochs, at
        // the prep's end and the step's, and the vine faces it moved, PLANT-SPREAD F): it
        // never begins the list afresh.
        u64::from(std::mem::take(&mut flora.slice_since[k as usize]))
    });
    flora.field.set_clock(flora.spread_map.as_ref(), &flora.slice_since);
    let (k, span) = (due?, span?);
    let map = flora.spread_map.clone().expect("the map was just made");
    Some((span, Active::slice(map, k)))
}

/// **The field's columns across a change of the slice clock** (GC-SLICE-FIX): the clock is
/// about to count every column from `count(x, z)`, while each last stepped on the slices of
/// the map it last stepped with ([`Flora::spread_map`], its counts `slice_since`, `lag`
/// ticks behind). Each field column and newborn stock is excused the difference
/// ([`crate::groundcover::GroundCover::owe_reslice`]). No map known for the old counts (a
/// load that never stepped spread): nothing is excused, and the field's fresher columns are
/// charged from the stalest.
fn owe_reslice(flora: &mut Flora, lag: u32, count: impl Fn(u32, u32) -> u32) {
    let Flora { field, spread_map, slice_since, .. } = flora;
    if let Some(old) = spread_map.as_ref().filter(|m| m.count() as usize == slice_since.len()) {
        field.owe_reslice(old, slice_since, lag, count);
    }
}

/// Whether world tick `world_tick` is a plant step's on a clock of `step_every`.
pub(crate) fn plant_tick(world_tick: u64, step_every: u32) -> bool {
    world_tick.is_multiple_of(u64::from(step_every.max(1)))
}

/// The seconds a plant step of `span` world ticks covers.
pub(crate) fn span_dt(span: u64) -> f64 {
    span as f64 * DT
}

/// The end of a body visit. Isolated phase tests can supply their own duration.
#[derive(Clone, Copy)]
pub(crate) enum BodyTime {
    Until(u64),
    #[cfg(test)]
    Fixed(f64),
}

impl BodyTime {
    pub(crate) fn dt(self, last: u64) -> f64 {
        match self {
            Self::Until(tick) => span_dt(tick - last),
            #[cfg(test)]
            Self::Fixed(dt) => dt,
        }
    }
}

/// Whether a periodic event falls inside the step's window of world ticks
/// `(tick − span, tick]`: some tick `t` there with `(key + t) mod period == 0`
/// (wrapping, as the per-tick checks always read it). The per-tick test is `span = 1`.
pub(crate) fn due_in_window(key: u64, tick: u64, span: u64, period: u64) -> bool {
    let period = period.max(1);
    (0..span.min(tick + 1)).any(|j| key.wrapping_add(tick - j).is_multiple_of(period))
}

/// `1 − exp(−rate · dt)`: the share a first-order decay at `rate` per second takes in
/// `dt` seconds, whatever the step.
pub(crate) fn decay_share(rate: f64, dt: f64) -> f64 {
    if rate <= 0.0 || dt <= 0.0 {
        0.0
    } else {
        -(-rate * dt).exp_m1()
    }
}

/// The world a tick runs against: the live one, which the drink withdraws from as it goes
/// (the chained tick), or a read copy, against which the drink is only planned (the
/// overlapped tick). Every other phase only reads it.
pub(crate) enum Target<'a> {
    Now(&'a mut World),
    Planned(&'a World),
}

impl Target<'_> {
    fn world(&self) -> &World {
        match self {
            Target::Now(w) => w,
            Target::Planned(w) => w,
        }
    }
}

/// One plant step in its parts, on one thread's call: [`prep`], the reads
/// ([`PlantStep::read`]), the drink's close ([`drink_close`]) and the rest
/// ([`finish_step`]). A schedule that overlaps the reads with the animals' calls the parts
/// itself (`Flora::begin_planned_clocked` and its siblings).
fn run(flora: &mut Flora, mut target: Target<'_>, threads: usize, span: u64, act: Active) {
    cubarium_voxel::voxel_phase!(FloraStep, {
        let mut step = prep(flora, target.world(), threads, span, act);
        step.read(flora, target.world(), threads);
        drink_close(flora, &mut step, &mut target, threads);
        finish_step(flora, target.world(), step, threads);
    });
}

/// **A plant step between its parts.** [`prep`] makes it; [`PlantStep::read`] fills its
/// light and the drink's plan reading the layer through `&Flora` only — the layer's sky
/// cache and drink scratch travel in here meanwhile, so nothing the reads write is the
/// layer's — and [`drink_close`] hands both back and books the drink; [`finish_step`]
/// consumes it. Not state: it lives inside one tick.
pub struct PlantStep {
    span: u64,
    /// The sites this step covers (PLANT-SPREAD): the whole layer, or one slice.
    act: Active,
    climate: Climate,
    /// The stocks decomposition may draw on: what each site held as the step began.
    pre: Vec<Pre>,
    film_steps: u64,
    film_sites: Vec<Site>,
    /// MYC-FIELD: the step's mycelium faces and troop sites ([`crate::mycelium::receivers`]),
    /// whose light the light phase reads beside the film's.
    myc_sites: Vec<Site>,
    myc_open: Vec<f64>,
    /// The layer's sky cache, out of it from [`prep`] to [`drink_close`].
    sky: Vec<(Site, f64)>,
    /// The layer's drink scratch, likewise.
    scratch: DrinkScratch,
    /// Light, moisture and feed results use the same order as `stand_areas`.
    /// Row `m` belongs to stand `mine[m]` until growth removes the dead.
    light: Vec<f64>,
    /// Each grown stand's crown room ([`crate::room`]), in `light`'s order.
    room: Vec<f64>,
    film_open: Vec<f64>,
    /// Per active stand, from the drink's close.
    moisture: Vec<Drink>,
    /// The ground-cover field's per-stock root reads (prep) and light (reads), and its
    /// light receivers, in field order ([`crate::groundcover`]).
    field_reads: Vec<crate::groundcover::FieldRead>,
    stand_areas: Vec<f64>,
    field_receivers: Vec<Stand>,
    field_light: Vec<f64>,
    /// Each field receiver's cover, for the field's shade on stands (GROUNDCOVER-2).
    field_covers: Vec<f64>,
    /// PLANT-FINISH: what [`PlantStep::plan_ahead`] computed beside the animals' reads, for
    /// the drink's close and the finish to apply; `None` where they compute it themselves.
    drink_split: Option<DrinkSplit>,
    feed_plan: Option<FeedPlan>,
    film_reads: Option<crate::film::FilmReads>,
}

impl std::fmt::Debug for PlantStep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlantStep").field("span", &self.span).finish_non_exhaustive()
    }
}

/// **The plant step's first part**, everything that removes a stand or touches what the
/// reads read: the decomposition snapshot, terrain pruning, the sky cache's version,
/// the cover's prep, drowning, and the vines' drink wants. Writes the layer.
fn prep(flora: &mut Flora, world: &World, threads: usize, span: u64, act: Active) -> PlantStep {
    prep_with_areas(flora, world, threads, span, act, |f, grid, act, mine| f.step_ground_m2_with(grid, act, mine, threads))
}

fn prep_with_areas(
    flora: &mut Flora,
    world: &World,
    threads: usize,
    span: u64,
    act: Active,
    ground_areas: impl FnOnce(&Flora, &cubarium_voxel::Config, &Active, &[u32]) -> (Vec<f64>, Vec<f64>),
) -> PlantStep {
    let dt = span_dt(span);
    // PLANT-SPREAD F: a spread step lists the ground it moves from here.
    let listing = crate::spread::GroundListing::begin(!act.is_all());
    // PLANT-SPREAD C: a spread step tracks its edits of the stand list from here.
    // PLANT-SPREAD G: the slice's stands read off the column index kept from the last step.
    flora.spread_edits = cubarium_voxel::voxel_spot!("plant.spread_edits_begin", { (!act.is_all()).then(|| spread_edits_begin(flora, world, &act, threads)) });
    // GC-SLICE: the field's cells and seed entries filed by this map's slices (once a map).
    flora.field.prepare(&act);
    // The stocks decomposition is allowed to draw on: what each site held when the tick
    // started, taken before anything at all moves. Litter, dead wood and carrion deposited
    // by this tick's drownings, senescence and deaths are eligible from the next tick, per
    // §5; a consumer's deposit from the previous inter-tick is in here, because the
    // snapshot is taken before the tick and the deposit happened before that. Sites this
    // tick removes are simply never looked up again.
    // A spread step (PLANT-SPREAD) decomposes only its own slice's ground, found once.
    let mine_ground = cubarium_voxel::voxel_spot!("plant.act_ground", {
        let (entries, _probes, _runs) = flora.ground_slices.select(&act, &flora.ground);
        #[cfg(feature = "profile")]
        {
            use cubarium_voxel::profile::{Count, add};
            add(Count::ActGroundProbes, _probes);
            add(Count::ActGroundRuns, _runs as u64);
            add(Count::ActGroundEntries, entries.len() as u64);
        }
        entries
    });
    cubarium_voxel::voxel_seq!(spots, "plant.pre_lists");
    // Every entry of its own slice may move (decomposition, the film, its stands' growth on
    // their own sites, all of them passes over the slice); the rest are marked as written.
    flora.ground_moves.clear();
    if !act.is_all() {
        flora.ground_moves.extend(mine_ground.iter().map(|&gi| flora.ground[gi as usize].site));
    }
    // The slice's sites holding film now (PLANT-SPREAD D): its film receivers are among them.
    let film_maybe: Vec<Site> = if act.is_all() {
        Vec::new()
    } else {
        mine_ground.iter().map(|&gi| &flora.ground[gi as usize]).filter(|g| g.film > 0.0).map(|g| g.site).collect()
    };
    // MYC-FIELD: the slice's faces holding mycelium now; none while no network lives.
    let myc_maybe: Vec<Site> = if flora.mycelium.is_empty() {
        Vec::new()
    } else {
        mine_ground.iter().map(|&gi| &flora.ground[gi as usize]).filter(|g| g.myc > 0.0).map(|g| g.site).collect()
    };
    let pre: Vec<Pre> = mine_ground
        .iter()
        .map(|&gi| &flora.ground[gi as usize])
        .map(|g| Pre {
            site: g.site,
            litter: g.litter,
            dead_wood: g.dead_wood,
            carrion: g.carrion,
        })
        .collect();
    cubarium_voxel::voxel_seq_next!(spots, "plant.prep_phases");
    cubarium_voxel::voxel_seq_next!(spots, "prep.prune");
    let pruned_ground = cubarium_voxel::voxel_phase!(Prune, { prune_unsupported(flora, world, &act, &mine_ground, threads) });
    cubarium_voxel::voxel_seq_next!(spots, "prep.sky_cover");
    cubarium_voxel::voxel_phase!(SkyCache, { refresh_sky_cache(flora, world) });
    // The latticevines: whole, or on a spread step those rooted in the slice (PLANT-SPREAD F).
    cubarium_voxel::voxel_phase!(Cover, {
        match act.map() {
            None => crate::cover::prep(flora, world),
            Some(map) => crate::cover::prep_slice(flora, world, map, act.index(), threads),
        }
    });
    list_faces(flora);
    cubarium_voxel::voxel_seq_next!(spots, "prep.drown");
    cubarium_voxel::voxel_phase!(Drown, { drown(flora, world, threads, &act) });
    {
        let Flora { config, field, ground, ledger, .. } = &mut *flora;
        cubarium_voxel::voxel_phase!(Drown, {
            crate::groundcover::drown(config, field, ground, ledger, &world.view(), dt, &act)
        });
    }

    cubarium_voxel::voxel_seq_next!(spots, "prep.film_vines");
    let climate = Climate {
        dt,
        ..Climate::of(world, flora.config.upkeep_q10)
    };
    // On a film tick the light phase also reads the sky and canopy over every site
    // holding glassfilm (`film.rs`).
    let film_steps = crate::film::film_steps(flora.tick, span);
    let film_sites = if film_steps == 0 {
        Vec::new()
    } else if act.is_all() {
        crate::film::receivers(flora, &act)
    } else {
        crate::film::receivers_among(flora, &film_maybe)
    };
    // The vines' wants, here and not in the reads: reading their root boxes also writes
    // each vine's moisture, which the animals may read beside the reads.
    let mut scratch = std::mem::take(&mut flora.drink.0);
    debug_assert!(!scratch.pending, "a planned drink was never settled");
    cubarium_voxel::voxel_phase!(Drink, {
        let view = world.view();
        let DrinkScratch {
            vine_box,
            vine_drinkable,
            vine_wants,
            vine_seep_from,
            ..
        } = &mut scratch;
        *vine_seep_from = cubarium_voxel::voxel_spot!("drink.vine_wants", { crate::cover::drink_wants(flora, &view, vine_box, vine_drinkable, vine_wants, BodyTime::Until(flora.tick), threads) });
    });
    // PLANT-SPREAD F: what this part moved of the ground (the drowned stands' remains, all
    // through the marked writes) is listed now, for the readers beside the plant reads; the
    // slice's own entries at the step's end.
    cubarium_voxel::voxel_seq_next!(spots, "prep.publish");
    // SIGHT-PUSH: the field's cells this part drowned or took out (pruned, emptied) listed
    // with their showing now, as the stands' and the ground's are below: the animals read
    // the field beside the plant reads, before the step's finish syncs the rest.
    {
        let Flora { config, field, .. } = &mut *flora;
        crate::groundcover::sync_pending(config, field);
    }
    list_ground(flora, listing.end());
    // PLANT-SPREAD C: the stands pruned and drowned leave the crowns (and the animals'
    // caches, which read beside the plant reads) now, by splices; ground entries dropped
    // (a terrain edit) mean the ground may have moved anywhere.
    if !act.is_all() {
        publish_spliced(flora, world, false, pruned_ground, pruned_ground);
    }
    let mine = flora.spread_edits.as_ref().map_or(&[][..], |edits| &edits.mine);
    cubarium_voxel::voxel_seq_next!(spots, "prep.areas_field");
    let (stand_areas, field_areas) = ground_areas(flora, world.config(), &act, mine);
    // GC-SLICE: the step's field cells (the slice's own on a spread step), the ones the areas
    // above were read for; the field's per-stock vectors are flat over their stocks.
    let field_mine = flora.field.members(&act);
    let (field_reads, field_receivers) = cubarium_voxel::voxel_phase!(Drink, {
        let view = world.view();
        let DrinkScratch { field_wants, field_ids, field_slots, .. } = &mut scratch;
        let Flora { config, field, .. } = &mut *flora;
        let reads = cubarium_voxel::voxel_spot!("drink.field_wants", { crate::groundcover::drink_wants(config, field, &field_mine, &field_areas, &view, field_wants, field_ids, field_slots, dt, threads) });
        (reads, crate::groundcover::receivers(config, field, &field_mine))
    });
    cubarium_voxel::voxel_seq_next!(spots, "plant.prep_tail");
    let myc_sites = if flora.mycelium.is_empty() { Vec::new() } else { crate::mycelium::receivers(&flora.mycelium, myc_maybe, &act) };
    let field_covers = crate::groundcover_spread::receiver_covers(&flora.field, &field_mine);
    PlantStep {
        span,
        act,
        climate,
        pre,
        film_steps,
        film_sites,
        myc_sites,
        myc_open: Vec::new(),
        sky: std::mem::take(&mut flora.sky),
        scratch,
        light: Vec::new(),
        room: Vec::new(),
        film_open: Vec::new(),
        moisture: Vec::new(),
        field_reads,
        field_receivers,
        stand_areas,
        field_light: Vec::new(),
        field_covers,
        drink_split: None,
        feed_plan: None,
        film_reads: None,
    }
}

impl PlantStep {
    /// **The plant step's reads**: light, then the drink's per-stand reads, per-voxel
    /// totals and per-voxel bounds (the plan). Reads the layer through `&Flora` and writes
    /// only this step: the sky cache it carries and the drink scratch.
    pub(crate) fn read(&mut self, flora: &Flora, world: &World, threads: usize) {
        // MYC-FIELD: the mycelium's faces read the film's light, in one list with the film's.
        let merged = (!self.myc_sites.is_empty()).then(|| merge_sites(&self.film_sites, &self.myc_sites));
        let (light, film_open, field_light) = cubarium_voxel::voxel_phase!(Light, {
            light_per_stand(
                &flora.config,
                &flora.stands,
                &mut self.sky,
                world,
                merged.as_deref().unwrap_or(&self.film_sites),
                &self.field_receivers,
                &self.field_covers,
                threads,
                &self.act,
                &flora.spread_edits,
                &flora.crowns,
            )
        });
        self.light = light;
        match &merged {
            None => self.film_open = film_open,
            Some(all) => {
                self.film_open = pick_sites(all, &film_open, &self.film_sites);
                self.myc_open = pick_sites(all, &film_open, &self.myc_sites);
            }
        }
        self.field_light = field_light;
        // The light rule's crown room (Wrysk 2026-12-14), for the same stands in the same
        // order, read beside the light off the same frozen crowns.
        self.room = cubarium_voxel::voxel_phase!(Light, {
            cubarium_voxel::voxel_spot!("light.room", {
                let mine = crate::spread::mine(&self.act, &flora.spread_edits, &flora.stands);
                let c = world.config();
                let (room, _count) = crate::room::crown_room(&flora.config, &flora.stands, c.wrap(), c.voxel_m, &mine, &flora.crowns, threads);
                #[cfg(feature = "profile")]
                {
                    cubarium_voxel::profile::spot::count("n.room.receivers", _count.receivers);
                    cubarium_voxel::profile::spot::count("n.room.columns", _count.columns);
                    cubarium_voxel::profile::spot::count("n.room.listed", _count.listed);
                    cubarium_voxel::profile::spot::count("n.room.rivals", _count.rivals);
                    cubarium_voxel::profile::spot::count("n.room.disc_tests", _count.disc_tests);
                    cubarium_voxel::profile::spot::count("n.room.fallback", _count.fallback);
                }
                room
            })
        });
        cubarium_voxel::voxel_phase!(Drink, {
            cubarium_voxel::voxel_spot!("drink.reads", { drink_reads(flora, &self.stand_areas, &self.sky, world, threads, &mut self.scratch, BodyTime::Until(flora.tick), &self.act) })
        });
    }

    /// **PLANT-FINISH: the finish's plans, beside the animals' reads.** After [`Self::read`],
    /// against the layer through `&Flora` as the animals read it: the planned drink's split
    /// ([`drink_split`]), feed's wants ([`feed_plan`]) off it, and the film's reads of the
    /// world ([`crate::film::FilmReads`]). Each is applied where it was computed before, in
    /// the same order; each reads nothing that anything between here and its apply writes
    /// (said at each plan). The overlapped tick only: the chained tick's drink is withdrawn
    /// first, and its finish computes them itself.
    pub(crate) fn plan_ahead(&mut self, flora: &Flora, world: &World, threads: usize) {
        if late_plans() {
            return;
        }
        let split = cubarium_voxel::voxel_spot!("plan.drink_split", { drink_split(flora, threads, &mut self.scratch, true) });
        self.feed_plan = Some(cubarium_voxel::voxel_spot!("plan.feed", {
            feed_plan(flora, world, &split.out, threads, BodyTime::Until(flora.tick), &self.act)
        }));
        self.drink_split = Some(split);
        if self.film_steps > 0 {
            self.film_reads = Some(cubarium_voxel::voxel_spot!("plan.film", {
                crate::film::FilmReads::of(&flora.config, world, &self.film_sites, threads)
            }));
        }
    }
}

/// **The drink's close**: the sky cache and the scratch back in the layer, and the drink
/// taken (the chained tick: from the live world now) or held as the plan (the overlapped
/// tick), each stand's and vine's share credited.
fn drink_close(flora: &mut Flora, step: &mut PlantStep, target: &mut Target<'_>, threads: usize) {
    flora.sky = std::mem::take(&mut step.sky);
    let mut scratch = std::mem::take(&mut step.scratch);
    step.moisture = cubarium_voxel::voxel_phase!(Drink, {
        cubarium_voxel::voxel_spot!("drink.settle", {
            match step.drink_split.take() {
                // PLANT-FINISH: split beside the animals' reads; booked here, in its place.
                Some(split) => {
                    debug_assert!(matches!(target, Target::Planned(_)), "a split ahead is a plan's");
                    #[cfg(test)]
                    early_applied_add(0);
                    drink_book(flora, split, &mut scratch, true)
                }
                None => drink_settle(flora, target, threads, &mut scratch),
            }
        })
    });
    flora.drink.0 = scratch;
}

/// **The plant step's last part**: defences relax, then feed, growth, the cover's growth,
/// decomposition and the film, the seed bank, propagation and the crowns.
fn finish_step(flora: &mut Flora, world: &World, step: PlantStep, threads: usize) {
    let PlantStep {
        span,
        act,
        climate,
        pre,
        film_steps,
        film_sites,
        myc_sites,
        myc_open,
        light,
        room,
        film_open,
        moisture,
        field_reads,
        field_light,
        feed_plan: early_feed,
        film_reads,
        ..
    } = step;
    let dt = climate.dt;
    let listing = crate::spread::GroundListing::begin(!act.is_all());
    // The induced grazing defence relaxes at each species' half-life
    // (`design/handoffs/voxel-lifespan-defence-2026-09-25.md`, B). Nothing in the step
    // before this reads it; the animals' reads beside the plant reads see it as the last
    // step left it.
    cubarium_voxel::voxel_spot!("plant.decay_defences", { decay_defences(flora, &act) });
    let substrate = cubarium_voxel::voxel_phase!(Feed, {
        match early_feed {
            Some(plan) => {
                #[cfg(test)]
                early_applied_add(1);
                feed_apply(flora, plan)
            }
            None => feed(flora, world, &moisture, threads, BodyTime::Until(flora.tick), &act),
        }
    });
    // Runner daughters' support, out of their parents' reserves, before either grows.
    cubarium_voxel::voxel_phase!(Grow, { cubarium_voxel::voxel_spot!("grow.runners", { support_runners(flora, &light, &moisture, climate, &act) }) });
    cubarium_voxel::voxel_phase!(Grow, {
        grow(flora, world, &light, &room, climate, &moisture, &substrate, threads, &act)
    });
    // A bloom's start is keyed by the clock (PLANT-SPREAD F): on a spread step, the plant tick
    // of the clock's first slice, the same for every slice of one clock.
    let cycle_start = match act.map() {
        None => flora.tick,
        Some(map) => flora.tick.saturating_sub(u64::from(act.index()) * u64::from(flora.schedule.every) / u64::from(map.count())),
    };
    cubarium_voxel::voxel_phase!(Cover, { cubarium_voxel::voxel_spot!("cover.grow", { crate::cover::grow(flora, world, climate, span, cycle_start, threads) }) });
    cubarium_voxel::voxel_spot!("plant.list_faces", { list_faces(flora) });
    if !flora.field.is_empty() {
        let Flora { config, field, ground, ledger, .. } = &mut *flora;
        cubarium_voxel::voxel_phase!(Grow, {
            cubarium_voxel::voxel_spot!("grow.field", { crate::groundcover::grow(config, field, ground, ledger, &field_light, &field_reads, climate, &act) })
        });
    }
    cubarium_voxel::voxel_phase!(Decompose, { decompose(flora, &pre, dt, &act, threads) });
    if film_steps > 0 {
        #[cfg(test)]
        if film_reads.is_some() {
            early_applied_add(2);
        }
        let open: Vec<(Site, f64)> = film_sites.into_iter().zip(film_open).collect();
        // Timed with decomposition: the profile has no phase of its own for it.
        cubarium_voxel::voxel_phase!(Decompose, {
            cubarium_voxel::voxel_spot!("film.step", { crate::film::step(flora, world, &open, film_reads.as_ref(), climate.daylight, film_steps, &act, threads) })
        });
    }
    // MYC-FIELD: the mycelium after the film, on the slice's faces with the slice's `dt`.
    if !flora.mycelium.networks.is_empty() {
        let open: Vec<(Site, f64)> = myc_sites.into_iter().zip(myc_open).collect();
        cubarium_voxel::voxel_phase!(Decompose, {
            cubarium_voxel::voxel_spot!("myc.step", { crate::mycelium::step(flora, world, &open, climate.daylight, dt, &act, threads) })
        });
    }
    // Build the configured column index inside the seed bank's time and keep it
    // through propagation's reads. `off` retains searches, scans and full settling.
    let cols = cubarium_voxel::voxel_phase!(SeedBank, {
        let c = world.config();
        let scratch = flora.column_scratch.take();
        let mut cols = match (scratch, flora.spread_edits.as_mut()) {
            // PLANT-SPREAD G: the index the step began with, repaired by the step's own edits.
            (Some(mut cols), Some(edits)) if cols.sync == crate::columns::ColumnSync::Live && cols.dims() == (c.width, c.depth) => {
                cols.repair_ranges(&flora.stands, &mut edits.dirty);
                debug_assert!(cols.is_fresh(&flora.stands), "the repaired column index is a fresh build's");
                cols.settled = false;
                cols.settle_touched = flora.config.column_index == crate::ColumnIndex::Settle;
                Some(cols)
            }
            (scratch, _) => crate::columns::StandColumns::for_step_reusing(flora.config.column_index, &flora.stands, c.width, c.depth, scratch),
        };
        // From here the step's edits are noted for the next step's repair.
        if let (Some(cols), Some(edits)) = (cols.as_mut(), flora.spread_edits.as_mut()) {
            cols.sync = crate::columns::ColumnSync::Live;
            edits.dirty.clear();
        }
        cubarium_voxel::voxel_spot!("seedbank.checks", { crate::seeds::seed_bank(flora, world, span, &act, cols.as_mut(), threads) });
        cols
    });
    cubarium_voxel::voxel_phase!(Propagate, {
        cubarium_voxel::voxel_spot!("propagate.stands", { crate::seeds::propagate_with(flora, world, BodyTime::Until(flora.tick), cycle_start, threads, &act, cols.as_ref()) })
    });
    // Its lists kept for the next step's (PLANT-SPREAD D).
    flora.column_scratch = cols;
    // The ground-cover field's spread, seed rain and establishment (GROUNDCOVER-2).
    cubarium_voxel::voxel_phase!(Propagate, { cubarium_voxel::voxel_spot!("propagate.field", { crate::groundcover_spread::step(flora, world, span, dt, &act) }) });
    // GC-SLICE-FIX: the step's columns have had their time; their excuses are spent.
    flora.field.settle_excused(&act);
    // Growth, dieback, deaths, falls and germinations have all happened: the cached
    // crowns follow the stands they now describe. A spread step's (PLANT-SPREAD C) by the
    // runs it moved, its own slice's stands all read afresh.
    cubarium_voxel::voxel_spot!("crowns.publish", {
    cubarium_voxel::voxel_phase!(Crowns, {
        if act.is_all() {
            flora.spread_edits = None;
            flora.refresh_crowns(Some(world));
            // SIGHT-PUSH: the new log's piles, read off the ground the step left.
            flora.sync_piles();
        } else {
            // PLANT-SPREAD F: the ground it moved, listed.
            let mut moved = std::mem::take(&mut flora.ground_moves);
            moved.extend(listing.end());
            #[cfg(feature = "profile")]
            cubarium_voxel::profile::spot::count("crowns.ground_moved", moved.len() as u64);
            cubarium_voxel::voxel_spot!("crowns.list_ground", { list_ground_with(flora, moved, threads) });
            cubarium_voxel::voxel_spot!("crowns.spliced", { publish_spliced(flora, world, true, true, false) });
            // PLANT-SPREAD G: the column index carried to the next step with the slabs this
            // step edited after the seed bank's repair.
            let token = columns_token(flora);
            if let (Some(cols), Some(edits)) = (flora.column_scratch.as_mut(), flora.spread_edits.as_mut())
                && cols.sync == crate::columns::ColumnSync::Live
            {
                cols.sync = crate::columns::ColumnSync::Carried { token, dirty: std::mem::take(&mut edits.dirty) };
            }
            flora.spread_edits = None;
            // SIGHT-PUSH: every move of the step is listed now; piles the log no longer
            // knows (a new log since, or a step that moved the ground anywhere) read afresh.
            flora.sync_piles();
        }
    });
    });
    // The field's showing likewise, its changed cells onto the consumers' dirty list.
    cubarium_voxel::voxel_spot!("crowns.field_shown", {
    cubarium_voxel::voxel_phase!(Crowns, { crate::groundcover::sync_shown_with(&flora.config, &mut flora.field, &act, threads) });
    });
    #[cfg(feature = "profile")]
    {
        use cubarium_voxel::profile::{Count, add};
        add(Count::Stands, flora.stands.len() as u64);
        add(Count::GroundSites, flora.ground.len() as u64);
    }
}

/// PLANT-SPREAD G: what vouches that the stand list is the one a spread step ended on: the
/// crowns' generation and spread epoch (every edit of the list outside a plant step refreshes
/// them) and the list's length.
fn columns_token(flora: &Flora) -> (u64, u64, usize) {
    (flora.crowns.generation(), flora.crowns.spread_epoch(), flora.stands.len())
}

/// **A spread step's tracked edits, begun** (PLANT-SPREAD C, G): the slice's stands found
/// through the column index the last spread step carried, repaired by the slabs it edited
/// since, or built whole when nothing vouches for it; by one pass over the list without one
/// (`column_index = off`, a stand off the world). The index is kept live for the seed bank.
fn spread_edits_begin(flora: &mut Flora, world: &World, act: &Active, threads: usize) -> crate::spread::StandEdits {
    let c = world.config();
    let token = columns_token(flora);
    let cols = if flora.config.column_index == crate::ColumnIndex::Off {
        None
    } else {
        match flora.column_scratch.take() {
            Some(mut cols) if cols.dims() == (c.width, c.depth) && matches!(&cols.sync, crate::columns::ColumnSync::Carried { token: t, .. } if *t == token) => {
                let crate::columns::ColumnSync::Carried { mut dirty, .. } = std::mem::replace(&mut cols.sync, crate::columns::ColumnSync::Stale) else {
                    unreachable!("matched as carried")
                };
                cols.repair_ranges(&flora.stands, &mut dirty);
                debug_assert!(cols.is_fresh(&flora.stands), "the carried column index, repaired, is a fresh build's");
                Some(cols)
            }
            scratch => crate::columns::StandColumns::rebuild_from(&flora.stands, c.width, c.depth, scratch),
        }
    };
    let mine = act.stands_indexed(&flora.stands, cols.as_ref(), threads);
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::add(cubarium_voxel::profile::Count::SliceStands, mine.len() as u64);
    flora.column_scratch = cols.map(|mut cols| {
        cols.sync = crate::columns::ColumnSync::Live;
        cols
    });
    crate::spread::StandEdits::with_mine(act, &flora.stands, mine)
}

/// PLANT-SPREAD F: ground sites a spread step moved, onto the change list (each once).
/// SIGHT-PUSH: each with its pile's whole voxels now, which the log publishes on its sight
/// list when they moved; the entries found by one galloping walk of the sorted ground.
fn list_ground(flora: &mut Flora, moved: Vec<Site>) {
    list_ground_with(flora, moved, 1);
}

/// [`list_ground`], sorted on `threads` workers.
fn list_ground_with(flora: &mut Flora, moved: Vec<Site>, threads: usize) {
    let moved = sorted_unique(moved, threads);
    let (config, ground, touched) = (&flora.config, &flora.ground, &mut flora.crowns.touched);
    let mut k = 0;
    for site in moved {
        let rest = &ground[k..];
        let mut hi = 1;
        while hi < rest.len() && rest[hi].site < site {
            hi *= 2;
        }
        k += rest[..rest.len().min(hi + 1)].partition_point(|g| g.site < site);
        let cells = ground.get(k).filter(|g| g.site == site).map_or(0, |g| config.pile_cells(g, config.voxel_m));
        touched.ground(site);
        touched.pile(site, cells);
    }
}

/// The fewest sites a worker sorts in [`sorted_unique`].
const SORT_PIECE: usize = 1024;

/// `sites` sorted and each once. PAR-FINISH: a spread step marks ~11,000 ground sites, most
/// of them several times, and their sort was a third of a millisecond on one thread; sorted
/// in pieces on the workers and merged here, with the same result.
pub(crate) fn sorted_unique(mut sites: Vec<Site>, threads: usize) -> Vec<Site> {
    if piece_count(sites.len(), threads, SORT_PIECE, 1) <= 1 {
        sites.sort_unstable();
        sites.dedup();
        return sites;
    }
    #[cfg(test)]
    finish_count(FinishCount::SortedInPieces, 1);
    let all = &sites[..];
    let mut runs: Vec<Vec<Site>> = for_pieces(all.len(), threads, SORT_PIECE, 1, |range| {
        let mut run = all[range].to_vec();
        run.sort_unstable();
        run.dedup();
        run
    });
    while runs.len() > 1 {
        let mut next = Vec::with_capacity(runs.len().div_ceil(2));
        let mut it = runs.into_iter();
        while let Some(a) = it.next() {
            match it.next() {
                None => next.push(a),
                Some(b) => {
                    let mut out = Vec::with_capacity(a.len() + b.len());
                    let (mut i, mut j) = (0, 0);
                    while i < a.len() || j < b.len() {
                        let take = if j >= b.len() || (i < a.len() && a[i] <= b[j]) { a[i] } else { b[j] };
                        if i < a.len() && a[i] == take {
                            i += 1;
                        }
                        if j < b.len() && b[j] == take {
                            j += 1;
                        }
                        out.push(take);
                    }
                    next.push(out);
                }
            }
        }
        runs = next;
    }
    runs.pop().unwrap_or_default()
}

/// PLANT-SPREAD F: the vine faces a spread step's cover phases moved, onto the change list.
fn list_faces(flora: &mut Flora) {
    for s in flora.cover.take_listed() {
        flora.crowns.touched.face(s as usize);
    }
}

/// PLANT-SPREAD C: the crowns brought up by the spread step's edits so far
/// ([`crate::spread::StandEdits`]), the slice's own stands among them when `reread`, and the
/// change list's epoch closed with the ground marked as moved anywhere. The edits begin
/// again from the list now.
fn publish_spliced(flora: &mut Flora, world: &World, reread: bool, ground_moved: bool, ground_all: bool) {
    let Some(edits) = flora.spread_edits.as_mut() else { return };
    if reread {
        let mine = std::mem::take(&mut edits.mine);
        edits.reread(runs(&mine));
        edits.mine = mine;
    }
    let (splices, structural) = edits.take();
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::spot::count("crowns.splices", splices.list().len() as u64);
    // Nothing removed and no ground dropped: nothing a reader holds moved.
    if splices.is_identity() && !ground_moved {
        return;
    }
    let wrap = world.config().wrap();
    if !flora.crowns.refresh_spliced(&flora.config, &flora.stands, &splices, &structural, wrap, ground_all) {
        // The cache described another list (a decode without a world): it refreshed whole.
        debug_assert!(splices.to_len as usize == flora.stands.len());
    }
}

/// [`step_planned`] on the plant clock in its parts, for a schedule that runs the reads
/// beside the animals' own: the clock and [`prep`], `None` on a tick that is not a plant
/// step.
pub(crate) fn begin_planned(flora: &mut Flora, world: &World, threads: usize) -> Option<PlantStep> {
    let (span, act) = advance(flora, true, world)?;
    Some(cubarium_voxel::voxel_phase!(FloraStep, { prep(flora, world, threads, span, act) }))
}

/// The planned drink's close for [`begin_planned`]'s step: the plan is then held in the
/// layer for `take_plan`.
pub(crate) fn plan_drink(flora: &mut Flora, step: &mut PlantStep, world: &World, threads: usize) {
    cubarium_voxel::voxel_phase!(FloraStep, {
        drink_close(flora, step, &mut Target::Planned(world), threads)
    });
}

/// The rest of [`begin_planned`]'s step.
pub(crate) fn finish_planned(flora: &mut Flora, step: PlantStep, world: &World, threads: usize) {
    cubarium_voxel::voxel_phase!(FloraStep, { finish_step(flora, world, step, threads) });
}

#[cfg(test)]
thread_local! {
    /// PLANT-FINISH, tests only: the finish's plans computed where they were before
    /// ([`PlantStep::plan_ahead`] does nothing), for the calling thread.
    static LATE_PLANS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
thread_local! {
    /// PLANT-FINISH, tests only: how many early plans this thread applied: the drink's
    /// split, feed's wants, the film's reads.
    static EARLY_APPLIED: std::cell::Cell<[u32; 3]> = const { std::cell::Cell::new([0; 3]) };
}

#[cfg(test)]
fn early_applied_add(k: usize) {
    EARLY_APPLIED.with(|c| {
        let mut n = c.get();
        n[k] += 1;
        c.set(n);
    });
}

/// How many early plans this thread has applied, by kind (tests only).
#[cfg(test)]
pub(crate) fn early_applied() -> [u32; 3] {
    EARLY_APPLIED.with(|c| c.get())
}

/// Whether [`PlantStep::plan_ahead`] leaves the plans to the finish (tests only).
fn late_plans() -> bool {
    #[cfg(test)]
    {
        LATE_PLANS.with(|c| c.get())
    }
    #[cfg(not(test))]
    {
        false
    }
}

/// Run `f` with the finish's plans computed early (`late` false, the overlapped tick's way)
/// or where they were before (tests only).
#[cfg(test)]
pub(crate) fn with_late_plans<R>(late: bool, f: impl FnOnce() -> R) -> R {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            LATE_PLANS.with(|c| c.set(self.0));
        }
    }
    let _reset = Reset(LATE_PLANS.with(|c| c.replace(late)));
    f()
}

/// The fewest stands a worker is handed: under this a split costs more than it saves.
const MIN_CHUNK: usize = 256;
/// The fewest of the vines' drink wants a worker shares out (a want is one search of a band).
const WANT_CHUNK: usize = 2048;

#[cfg(test)]
thread_local! {
    /// PLANT-THREADS, tests only: `(serial reference, chunk floor)` for the calling thread.
    static TEST_PIECES: std::cell::Cell<(bool, Option<usize>)> = const { std::cell::Cell::new((false, None)) };
}

/// PLANT-THREADS: whether the plant step's threaded pieces run their serial loops instead,
/// the reference their same-result tests hold them to. Always `false` outside tests.
pub(crate) fn serial_reference() -> bool {
    #[cfg(test)]
    {
        TEST_PIECES.with(|t| t.get().0)
    }
    #[cfg(not(test))]
    {
        false
    }
}

/// A piece's chunk floor: `floor`, or a test's own (a small world split as a big one is).
pub(crate) fn chunk_floor(floor: usize) -> usize {
    #[cfg(test)]
    {
        TEST_PIECES.with(|t| t.get().1).unwrap_or(floor).max(1)
    }
    #[cfg(not(test))]
    {
        floor.max(1)
    }
}

/// Run `f` with the threaded pieces' test switches set on this thread, restored after.
#[cfg(test)]
pub(crate) fn with_test_pieces<R>(serial: bool, floor: usize, f: impl FnOnce() -> R) -> R {
    struct Restore((bool, Option<usize>));
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_PIECES.with(|t| t.set(self.0));
        }
    }
    let _restore = Restore(TEST_PIECES.with(|t| t.replace((serial, Some(floor)))));
    f()
}

/// How many contiguous chunks [`for_chunks`] splits `n` stands into for `threads` workers.
fn chunk_count(n: usize, threads: usize) -> usize {
    chunk_count_floor(n, threads, MIN_CHUNK)
}

/// [`chunk_count`] for items handed out at least `floor` to a worker.
pub(crate) fn chunk_count_floor(n: usize, threads: usize, floor: usize) -> usize {
    if cfg!(feature = "parallel") {
        threads.max(1).min(n / chunk_floor(floor)).max(1)
    } else {
        1
    }
}

/// Run `f` over `0..n` split into [`chunk_count`] contiguous ranges, chunk `k` with
/// `states[k]` (grown with `fresh` as needed), on the compute pool when there is more than
/// one chunk. The results come back **in chunk order** whatever order the workers finished
/// in, so a caller that folds them in that order gets exactly what one pass over `0..n`
/// would have built.
pub(crate) fn for_chunks<S: Send, T: Send + 'static>(
    n: usize,
    threads: usize,
    states: &mut Vec<S>,
    fresh: impl Fn() -> S,
    f: impl Fn(std::ops::Range<usize>, &mut S) -> T + Sync,
) -> Vec<T> {
    for_chunks_floor(n, threads, MIN_CHUNK, states, fresh, f)
}

/// [`for_chunks`] over items that are not stands: at least `floor` of them to a worker
/// (PLANT-THREADS: a vine's root box costs what a few stands' do, a face less than one).
pub(crate) fn for_chunks_floor<S: Send, T: Send + 'static>(
    n: usize,
    threads: usize,
    floor: usize,
    states: &mut Vec<S>,
    fresh: impl Fn() -> S,
    f: impl Fn(std::ops::Range<usize>, &mut S) -> T + Sync,
) -> Vec<T> {
    let chunks = chunk_count_floor(n, threads, floor);
    while states.len() < chunks {
        states.push(fresh());
    }
    let per = n.div_ceil(chunks);
    let range = |k: usize| (k * per).min(n)..((k + 1) * per).min(n);
    #[cfg(feature = "parallel")]
    if chunks > 1 {
        let pool = bevy_tasks::ComputeTaskPool::get_or_init(|| {
            bevy_tasks::TaskPoolBuilder::new()
                .num_threads(threads)
                .build()
        });
        let f = &f;
        let mut parts: Vec<(usize, T)> = pool.scope(|scope| {
            for (k, state) in states.iter_mut().take(chunks).enumerate() {
                let r = range(k);
                scope.spawn(async move { (k, f(r, state)) });
            }
        });
        parts.sort_by_key(|&(k, _)| k);
        return parts.into_iter().map(|(_, t)| t).collect();
    }
    states
        .iter_mut()
        .take(chunks)
        .enumerate()
        .map(|(k, state)| f(range(k), state))
        .collect()
}

#[cfg(test)]
thread_local! {
    /// PAR-FINISH, tests only: what the finish's threaded paths did on the calling thread
    /// ([`FinishCount`]).
    static FINISH_COUNTS: std::cell::Cell<[u64; FinishCount::N]> = const { std::cell::Cell::new([0; FinishCount::N]) };
}

/// PAR-FINISH, tests only: what a fixture made the finish's threaded paths do.
#[cfg(test)]
#[derive(Clone, Copy, Debug)]
pub(crate) enum FinishCount {
    /// Seed-bank verdicts taken from the read-ahead.
    AheadUsed,
    /// Seed-bank verdicts read ahead but read again (something they read had moved).
    AheadStale,
    /// Spore faces whose gates were read on the workers.
    SporeFaces,
    /// Film moves planned on the workers.
    FilmMoves,
    /// Growth chunks that held more than one run of the slice's stands.
    GrowChunksOverGaps,
    /// Ground-site lists sorted in pieces.
    SortedInPieces,
}

#[cfg(test)]
impl FinishCount {
    pub(crate) const N: usize = 6;
}

#[cfg(test)]
pub(crate) fn finish_count(k: FinishCount, n: u64) {
    FINISH_COUNTS.with(|c| {
        let mut v = c.get();
        v[k as usize] += n;
        c.set(v);
    });
}

/// The calling thread's [`FinishCount`]s so far (tests only).
#[cfg(test)]
pub(crate) fn finish_counts() -> [u64; FinishCount::N] {
    FINISH_COUNTS.with(|c| c.get())
}

/// PAR-FINISH: how many pieces [`for_pieces`] cuts `n` items into: at least `floor` items a
/// piece (a test's own floor, [`with_test_pieces`]), at most `per_thread` pieces a worker,
/// one on one thread.
pub(crate) fn piece_count(n: usize, threads: usize, floor: usize, per_thread: usize) -> usize {
    if cfg!(feature = "parallel") && threads > 1 {
        (threads * per_thread.max(1)).min(n / chunk_floor(floor)).max(1)
    } else {
        1
    }
}

/// PAR-FINISH: `f` over `0..n` cut into [`piece_count`] contiguous ranges on the compute
/// pool, the results **in range order** whatever order the workers finished in. More pieces
/// than workers (`per_thread` > 1) where the items' costs are uneven: a worker that
/// finishes early takes the next piece. Under `floor` items, or on one thread, `f(0..n)` on
/// the calling thread.
pub(crate) fn for_pieces<T: Send + 'static>(
    n: usize,
    threads: usize,
    floor: usize,
    per_thread: usize,
    f: impl Fn(std::ops::Range<usize>) -> T + Sync,
) -> Vec<T> {
    let pieces = piece_count(n, threads, floor, per_thread);
    if pieces <= 1 {
        return vec![f(0..n)];
    }
    let per = n.div_ceil(pieces);
    par_map(n.div_ceil(per), threads, |k| f(k * per..((k + 1) * per).min(n)))
}

// ------------------------------------------------------------------ 1. terrain

/// Drop every site whose support face a terrain edit took away, booking its stocks out.
/// Whether any ground entry was dropped. `mine_ground`: the step's ground entries, ascending.
fn prune_unsupported(flora: &mut Flora, world: &World, act: &Active, mine_ground: &[u32], threads: usize) -> bool {
    let Flora {
        config,
        stands,
        ground,
        ledger,
        field,
        spread_edits,
        mycelium,
        ..
    } = flora;
    let view = world.view();
    crate::groundcover::prune(config, field, ledger, &view, act, threads);
    // A face built over (a wall or a door cell where the ground was) holds nothing either.
    let supported = |site: Site| view.is_support(site.x as i64, site.y, site.z) && !built_site(&view, site);

    let mine = crate::spread::mine(act, spread_edits, stands);
    let gone = act.unsupported_with(&mine, stands.len(), |i| stands[i].site, supported, threads);
    for &i in &gone {
        let stand = &stands[i];
        let organic = stand.material();
        ledger.removed_organic_out += organic;
        ledger.removed_mineral_out += stand.mineral;
        ledger.removed_energy_out += config.species(stand.species).energy_density * organic;
    }
    stands.remove_at(&gone);
    crate::spread::removed(spread_edits, stands, &gone);

    let gone = act.unsupported_with(mine_ground, ground.len(), |i| ground[i].site, supported, threads);
    for &i in &gone {
        let g = &ground[i];
        flora.ground_slices.removed(g.site);
        // **Every** stock the site held, carrion included. Astra's R8.1: the three
        // carrion stocks were missing here, and since they are in `FloraView`'s own
        // totals that was an actual residual and not a missing label — a deposit of
        // `(0.4, 0.012, 0.9)` on a face the terrain then took away left residuals of
        // −0.4, −0.012 and −0.9, and so did a deposit made directly on an unsupported
        // site, which `Flora::deposit` promises to book out here.
        ledger.removed_organic_out += g.litter + g.dead_wood + g.carrion + g.film;
        ledger.removed_mineral_out += g.mineral
            + g.litter_mineral
            + g.dead_wood_mineral
            + g.carrion_mineral
            + g.film_mineral;
        ledger.removed_energy_out +=
            g.litter_energy + g.dead_wood_energy + g.carrion_energy + g.film_energy;
        // MYC-FIELD: its mycelium, and a troop standing on it, go out with it.
        crate::mycelium::removed_face(mycelium, ledger, g);
        // The seed bank goes out with the ground it sat on: a cohort whose support
        // face is gone has nowhere to germinate, and it is booked as removed rather
        // than dropped.
        if let Some(l) = g.vine_seeds {
            ledger.removed_organic_out += l.organic;
            ledger.removed_mineral_out += l.mineral;
            ledger.removed_energy_out += config.latticevine.energy_density * l.organic;
        }
        for c in &g.seeds {
            ledger.removed_organic_out += c.organic;
            ledger.removed_mineral_out += c.mineral;
            ledger.removed_energy_out += config.species(c.species).energy_density * c.organic;
        }
    }
    remove_at(ground, &gone);
    !gone.is_empty()
}

// ---------------------------------------------------------------- 2. sky cache

/// The sky cache is a site-sorted `Vec<(Site, f64)>` looked up by binary search: sky
/// visibility is pure geometry, so nothing but a material change can invalidate it, and a
/// `Vec` keeps iteration and insertion deterministic where a `HashMap` would not. When the
/// terrain version moves, the sites in the edits' sky cone are dropped
/// ([`cubarium_voxel::edit_log::SkyCone`], TERRAIN-EDITS) and every other kept; the whole
/// cache is dropped when the change record cannot list the edits or the world is another.
fn refresh_sky_cache(flora: &mut Flora, world: &World) {
    let view = world.view();
    let version = view.terrain_version;
    let id = view.terrain_cache_key().map(|k| k.0);
    if flora.sky_version != Some(version) {
        let edits: Option<Vec<cubarium_voxel::edit_log::Edit>> = flora
            .sky_version
            // A loaded cache binds to its paired world's journal on first use.
            .filter(|_| id.is_some() && (flora.sky_world.is_none() || flora.sky_world == id))
            .and_then(|v| view.terrain_changes_since(v))
            .map(Iterator::collect);
        match edits {
            Some(edits) => {
                cubarium_voxel::voxel_reader!(FloraSkyDrop);
                // Dropped: the sites in the edits' cone whose rays sample an edited cell.
                let cone = cubarium_voxel::edit_log::SkyCone::of(view.config, &edits);
                let mut cells: Vec<u32> = edits.iter().map(|e| e.cell).collect();
                cells.sort_unstable();
                cells.dedup();
                let plane = view.config.width * view.config.depth;
                let mut rows: Vec<u32> = cells.iter().map(|&i| i / plane).collect();
                rows.dedup();
                flora.sky.retain(|(s, _)| {
                    let (x, y, z) = (i64::from(s.x), s.y, s.z);
                    !(cone.contains(x, y, z) && view.sky_rays_touch_in(x, y, z, &cells, &rows, Some(&cone)))
                });
            }
            None => flora.sky.clear(),
        }
        flora.sky_version = Some(version);
    }
    flora.sky_world = id;
}

/// PAR-FINISH: the entry [`sky_at`] would make for `site`, its visibility `value` read
/// already (by a worker, from the same terrain): put in the cache if it is not there.
pub(crate) fn sky_note(cache: &mut Vec<(Site, f64)>, site: Site, value: f64) {
    if let Err(i) = cache.binary_search_by_key(&site, |e| e.0) {
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::add(cubarium_voxel::profile::Count::SkyRays, 1);
        cache.insert(i, (site, value));
    }
}

pub(crate) fn sky_at(cache: &mut Vec<(Site, f64)>, view: &VoxelView<'_>, site: Site) -> f64 {
    match cache.binary_search_by_key(&site, |e| e.0) {
        Ok(i) => cache[i].1,
        Err(i) => {
            #[cfg(feature = "profile")]
            cubarium_voxel::profile::add(cubarium_voxel::profile::Count::SkyRays, 1);
            let value = view.sky_visibility(site.x as i64, site.y, site.z);
            cache.insert(i, (site, value));
            value
        }
    }
}

/// [`sky_at`] for every stand, in `stands` order, in one pass: the stands and the cache
/// are both site-sorted, so one merge walk finds every cached site, the missing sites'
/// visibility is computed (split over `threads` when there are enough of them — a moved
/// terrain misses every site), and they are merged in. The same values, and the same
/// cache entries in the same order, as one [`sky_at`] per stand.
pub(crate) fn sky_all(
    cache: &mut Vec<(Site, f64)>,
    view: &VoxelView<'_>,
    stands: &StandStore,
    threads: usize,
) -> Vec<f64> {
    sky_sites(cache, view, stands.len(), |i| stands[i].site, threads)
}

/// [`sky_all`] over any ascending list of `n` sites, `site(i)` the `i`-th.
pub(crate) fn sky_sites(
    cache: &mut Vec<(Site, f64)>,
    view: &VoxelView<'_>,
    n: usize,
    site: impl Fn(usize) -> Site + Sync,
    threads: usize,
) -> Vec<f64> {
    let mut open = vec![0.0; n];
    let mut missing: Vec<usize> = Vec::new();
    let mut k = 0;
    for i in 0..n {
        let s = site(i);
        while k < cache.len() && cache[k].0 < s {
            k += 1;
        }
        if k < cache.len() && cache[k].0 == s {
            open[i] = cache[k].1;
        } else {
            missing.push(i);
        }
    }
    if missing.is_empty() {
        return open;
    }
    cubarium_voxel::voxel_reader!(FloraSky);
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::add(
        cubarium_voxel::profile::Count::SkyRays,
        missing.len() as u64,
    );
    let values: Vec<f64> = for_chunks(
        missing.len(),
        threads,
        &mut Vec::new(),
        || (),
        |r, _| {
            r.map(|m| {
                let site = site(missing[m]);
                view.sky_visibility(site.x as i64, site.y, site.z)
            })
            .collect::<Vec<f64>>()
        },
    )
    .concat();
    let old = std::mem::take(cache);
    cache.reserve(old.len() + missing.len());
    let mut fresh = missing.iter().zip(&values).peekable();
    for entry in old {
        while let Some((&i, &v)) = fresh.next_if(|(i, _)| site(**i) < entry.0) {
            open[i] = v;
            cache.push((site(i), v));
        }
        cache.push(entry);
    }
    for (&i, &v) in fresh {
        open[i] = v;
        cache.push((site(i), v));
    }
    open
}

/// `fresh` (site-sorted, none of its sites in `cache`) merged into the site-sorted `cache`:
/// the vector sorting their concatenation by site gives, the cache's tail moved once per
/// fresh entry instead of the whole cache sorted again (PAR-START).
pub(crate) fn merge_sky(cache: &mut Vec<(Site, f64)>, fresh: &[(Site, f64)]) {
    let Some(&first) = fresh.first() else { return };
    let at: Vec<usize> = fresh.iter().map(|e| cache.partition_point(|c| c.0 < e.0)).collect();
    let mut end = cache.len();
    cache.resize(end + fresh.len(), first);
    for j in (0..fresh.len()).rev() {
        let p = at[j];
        cache.copy_within(p..end, p + j + 1);
        cache[p + j] = fresh[j];
        end = p;
    }
}

// ----------------------------------------------------------------- 3. drowning

fn drown(flora: &mut Flora, world: &World, threads: usize, act: &Active) {
    let Flora {
        config,
        stands,
        ground,
        ledger,
        death_log,
        spread_edits,
        ..
    } = flora;
    let view = world.view();
    // Who drowns is a read per stand, split over threads; the deaths are booked in order.
    let mine = crate::spread::mine(act, spread_edits, stands);
    let doomed: Vec<usize> = {
        let (config, stands, view, mine) = (&*config, &*stands, &view, &mine[..]);
        for_chunks(
            mine.len(),
            threads,
            &mut Vec::new(),
            || (),
            |r, _| {
                r.map(|m| mine[m] as usize).filter(|&i| {
                    let stand = &stands[i];
                    let sc = config.species(stand.species);
                    // A rootstock outlives deep water: its shoots die back in its own step.
                    sc.rootstock_after_s <= 0.0
                        && view.water_depth_m(stand.site.x as i64, stand.site.y, stand.site.z) > sc.drown_depth_m
                })
                .collect::<Vec<usize>>()
            },
        )
        .concat()
    };
    for &i in doomed.iter().rev() {
        die(config, &view, &stands[i], ground, ledger, DeathCause::Drowned, death_log);
    }
    stands.remove_at(&doomed);
    crate::spread::removed(spread_edits, stands, &doomed);
    settle_places_in(config, stands, ledger, act, spread_edits);
}

/// Remove the entries at `doomed` — ascending, distinct indices — in one pass, keeping the
/// rest in order. One compaction instead of a `Vec::remove` (a shift of every later stand)
/// per death.
pub(crate) fn remove_at<T>(entries: &mut Vec<T>, doomed: &[usize]) {
    if doomed.is_empty() {
        return;
    }
    let mut next = 0;
    let mut i = 0;
    entries.retain(|_| {
        let gone = next < doomed.len() && doomed[next] == i;
        if gone {
            next += 1;
        }
        i += 1;
        !gone
    });
}

#[cfg(test)]
pub(crate) fn insert_sorted(config: &FloraConfig, stands: &mut StandStore, born: Vec<Stand>) {
    insert_sorted_at(config, stands, born);
}

/// Insert births into free places, returning their final ranks in ascending order.
pub(crate) fn insert_sorted_at(config: &FloraConfig, stands: &mut StandStore, born: Vec<Stand>) -> Vec<usize> {
    stands.insert_sorted(config, born)
}

/// Each face belongs to one slab. Visit every piece even after a plant changes place.
fn settle_range(
    config: &FloraConfig,
    stands: &mut StandStore,
    ledger: &mut FloraLedger,
    range: std::ops::Range<usize>,
) -> bool {
    let mut moved = false;
    for piece in stands.pieces_mut(range) {
        moved |= settle_places(config, piece, ledger);
    }
    moved
}

/// [`settle_places`] on the faces `sites` only (births and what they displaced): every other
/// face was settled already.
pub(crate) fn settle_places_at(
    config: &FloraConfig,
    stands: &mut StandStore,
    ledger: &mut FloraLedger,
    sites: &[Site],
    edits: &mut Option<crate::spread::StandEdits>,
) {
    let mut runs: Vec<std::ops::Range<usize>> =
        sites.iter().map(|&s| crate::on_site(stands, s)).filter(|r| !r.is_empty()).collect();
    runs.sort_unstable_by_key(|r| r.start);
    runs.dedup();
    for r in &runs {
        settle_range(config, stands, ledger, r.clone());
    }
    // A spread step's births may land over its slice's edge: their faces are read afresh.
    crate::spread::reread(edits, runs);
}

/// [`settle_places`] over a step's slice (PLANT-SPREAD): its stands' faces, the only ones
/// the step grew or emptied.
pub(crate) fn settle_places_in(
    config: &FloraConfig,
    stands: &mut StandStore,
    ledger: &mut FloraLedger,
    act: &Active,
    edits: &mut Option<crate::spread::StandEdits>,
) {
    if act.is_all() {
        let all = 0..stands.len();
        settle_range(config, stands, ledger, all);
        return;
    }
    // A face whose plants changed places is read afresh: the step's reads (light, the
    // animals' beside them) may come before its end (REVIEW-SIM-FIX).
    let moved: Vec<std::ops::Range<usize>> =
        runs(&crate::spread::mine(act, edits, stands)).into_iter().filter(|r| settle_range(config, stands, ledger, r.clone())).collect();
    crate::spread::reread(edits, moved);
}

/// The contiguous runs of an ascending index list.
pub(crate) fn runs(idx: &[u32]) -> Vec<std::ops::Range<usize>> {
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    for &i in idx {
        let i = i as usize;
        match out.last_mut() {
            Some(r) if r.end == i => r.end = i + 1,
            _ => out.push(i..i + 1),
        }
    }
    out
}

/// Whether two stands **on one face** shade each other: both plants ([`crate::FaceLayer`]).
/// A face's plant and its fungus never do.
#[inline]
pub(crate) fn same_face_shades(a: &Stand, b: &Stand) -> bool {
    a.place != crate::FaceLayer::Fungus && b.place != crate::FaceLayer::Fungus
}

/// **Each face's plants in their places** (CONTEST, [`crate::FaceLayer::Under`]): the taller
/// of a face's two plants by crown height holds [`crate::FaceLayer::Plant`] and the other
/// the place beneath (a tie keeps them as they are); a plant beneath with no plant above it
/// — the top one died — holds the face. A rise from beneath by height is booked in
/// [`FloraLedger::escapes`]. `stands` stays sorted by `(site, place)`. Whether any moved.
pub(crate) fn settle_places(config: &FloraConfig, stands: &mut [Stand], ledger: &mut FloraLedger) -> bool {
    use crate::FaceLayer;
    let n = stands.len();
    let mut moved = false;
    let mut i = 0;
    while i < n {
        let site = stands[i].site;
        let mut j = i + 1;
        while j < n && stands[j].site == site {
            j += 1;
        }
        // In `(site, place)` order the place beneath is the run's last.
        if j - i >= 1 && stands[j - 1].place == FaceLayer::Under {
            let u = j - 1;
            match (i..u).find(|&k| stands[k].place == FaceLayer::Plant) {
                None => {
                    stands[u].place = FaceLayer::Plant;
                    moved = true;
                }
                Some(p) => {
                    let height = |s: &Stand| config.species(s.species).crown_height_m_at(s.wood);
                    if height(&stands[u]) > height(&stands[p]) {
                        stands[u].place = FaceLayer::Plant;
                        stands[p].place = FaceLayer::Under;
                        ledger.escapes[stands[u].species.index()] += 1;
                        moved = true;
                    }
                }
            }
        }
        i = j;
    }
    if moved {
        // Nearly sorted: only the runs that moved are out of order.
        stands.sort_by_key(|s| (s.site, s.place));
    }
    moved
}

// -------------------------------------------------------------------- 4. light

/// Light for every stand, in `stands` order.
///
/// **Receivers as well as occluders** (the audit's §5, "Light needs receivers as well
/// as occluders"). A stand's income is assessed **per foliage layer**, at that layer's
/// own physical height, and the stand's light is the average over its layers weighted
/// by each layer's share of its **stock** — where its leaves actually are. A stand
/// whose rosette is in shade and whose crown is in the sun earns between the two, and
/// a plant browsed down to its crown earns more light than one browsed down to its
/// rosette, at the same total foliage.
///
/// An **occluder** is any foliage-bearing layer of another stand whose band top is at or
/// above the receiving layer's band top and whose footprint contains the receiver's
/// column (SHADE-REAL). It attenuates by Beer–Lambert, `exp(−share · optical_depth)`:
/// its [`crate::layers::StandLayer::optical_depth`] is `k_ext (1 − p) LAI` over its own
/// physical area, and the share ([`shade_share`]) is the part of its band above the
/// receiver's middle — all of it for a layer wholly above, half for two crowns of one
/// height, which therefore shade each other symmetrically instead of letting each other
/// off. A layer whose top is below the receiver's top shades it not at all, as before.
/// Porosity is the layer's gap fraction and enters only here — the cone sees a porous
/// canopy as leaves all the same (`design/voxel-encounter-contract-2026-09-21.md` §8).
///
/// A stand never shades itself.
pub(crate) fn founder_light(config: &FloraConfig, stands: &StandStore, world: &World) -> Vec<f64> {
    light_per_stand(config, stands, &mut Vec::new(), world, &[], &[], &[], 1, &Active::all(), &None, crate::CrownCache::none()).0
}

/// A spread step's light (PLANT-SPREAD) is read for its slice's stands only, shaded by the
/// stands within [`shade_reach`] of the slice. Results follow the receivers in stand order.
#[allow(clippy::too_many_arguments)]
/// Two ascending site lists merged, each site once.
fn merge_sites(a: &[Site], b: &[Site]) -> Vec<Site> {
    let mut out = Vec::with_capacity(a.len() + b.len());
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        let next = match (a.get(i), b.get(j)) {
            (Some(&x), Some(&y)) if x == y => {
                i += 1;
                j += 1;
                x
            }
            (Some(&x), Some(&y)) if x < y => {
                i += 1;
                x
            }
            (Some(_), Some(&y)) | (None, Some(&y)) => {
                j += 1;
                y
            }
            (Some(&x), None) => {
                i += 1;
                x
            }
            (None, None) => unreachable!(),
        };
        out.push(next);
    }
    out
}

/// The values of `all` (ascending, `values` in its order) at `want` (ascending, a subset).
fn pick_sites(all: &[Site], values: &[f64], want: &[Site]) -> Vec<f64> {
    let mut k = 0;
    want.iter()
        .map(|s| {
            while k < all.len() && all[k] < *s {
                k += 1;
            }
            if k < all.len() && all[k] == *s { values[k] } else { 0.0 }
        })
        .collect()
}

fn light_per_stand(
    config: &FloraConfig,
    stands: &StandStore,
    sky: &mut Vec<(Site, f64)>,
    world: &World,
    film: &[Site],
    field: &[Stand],
    field_cover: &[f64],
    threads: usize,
    act: &Active,
    edits: &Option<crate::spread::StandEdits>,
    crowns: &crate::CrownCache,
) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
    let view = world.view();
    let voxel_m = view.config.voxel_m;
    // The receivers, and which stands may shade them.
    let mine = crate::spread::mine(act, edits, stands);
    // PROFILE-3X: the light's parts and its counts.
    cubarium_voxel::voxel_seq!(spots, "light.shaders");
    #[cfg(feature = "profile")]
    {
        cubarium_voxel::profile::spot::count("n.light.receivers", mine.len() as u64);
        cubarium_voxel::profile::spot::count("n.light.field_receivers", field.len() as u64);
        cubarium_voxel::profile::spot::count("n.light.film_sites", film.len() as u64);
    }
    // PLANT-SPREAD C: the stands whose crown box (the crowns' reach index) covers a
    // receiver's column: a shade layer's footprint lies within its stand's widest disc
    // (`Crown::max_disc_span`), so every stand that can shade a receiver is among them.
    let reach_marks = (!act.is_all()).then(|| {
        let (w, d) = (view.config.width, view.config.depth);
        let mut near = vec![false; stands.len()];
        let cols = mine.iter().map(|&i| stands[i as usize].site).chain(film.iter().copied());
        for site in cols {
            for j in crowns.near_column(stands.len(), w, d, i64::from(site.x), site.z)? {
                near[j as usize] = true;
            }
        }
        Some(near)
    }).flatten();
    let shaders: Option<Vec<bool>> = (!act.is_all()).then(|| reach_marks.unwrap_or_else(|| {
        // Each stand's own reach: its widest foliage layer's footprint at its wood (the
        // bound [`shade_reach`] takes over every species at its largest).
        let widest: Vec<f64> = Species::ALL
            .iter()
            .map(|&sp| {
                config.species(sp).profile.iter().flat_map(|p| p.layers.iter())
                    .filter(|l| l.kind.bears_foliage())
                    .map(|l| l.radius)
                    .fold(0.0f64, f64::max)
            })
            .collect();
        stands
            .iter()
            .map(|s| {
                let r = config.species(s.species).crown_radius(s.wood, voxel_m) * widest[s.species.index()];
                act.near(s.site, if r.is_finite() { r.ceil() as i64 + 1 } else { i64::MAX / 4 })
            })
            .collect()
    }));
    // PLANT-SPREAD D: the stands the step reads, ascending (every stand on the whole step;
    // a spread step's shaders, its receivers among them), and every per-stand table below
    // by place in that list (`local`), so a slice's light costs its own neighbourhood.
    let cand: Vec<u32> = match &shaders {
        None => (0..stands.len() as u32).collect(),
        Some(near) => near.iter().enumerate().filter(|p| *p.1).map(|p| p.0 as u32).collect(),
    };
    // A receiver's place among the candidates (one is always its own shader's: its box
    // covers its own column), `None` for none: no layers, as before.
    let local_of = |j: usize| -> Option<usize> {
        if shaders.is_none() { Some(j) } else { cand.binary_search(&(j as u32)).ok() }
    };
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::spot::count("n.light.shader_candidates", cand.len() as u64);
    cubarium_voxel::voxel_seq_next!(spots, "light.layers");
    // Every candidate's foliage layers, flat: candidate `l`'s are `layers[span[l].0..span[l].1]`.
    // Built per chunk and joined in order: each stand's layers are its own arithmetic, so the
    // split changes nothing.
    let parts = for_chunks(
        cand.len(),
        threads,
        &mut Vec::new(),
        || (),
        |r, _| {
            let mut layers: Vec<Shade> = Vec::with_capacity(r.len() * 2);
            let mut span: Vec<(u32, u32)> = Vec::with_capacity(r.len());
            for l in r {
                let from = layers.len() as u32;
                shade_layers_into(config, &stands[cand[l] as usize], voxel_m, &mut layers);
                span.push((from, layers.len() as u32));
            }
            (layers, span)
        },
    );
    let mut layers: Vec<Shade> = Vec::with_capacity(parts.iter().map(|p| p.0.len()).sum());
    let mut span: Vec<(u32, u32)> = Vec::with_capacity(cand.len());
    for (l, sp) in parts {
        let base = layers.len() as u32;
        span.extend(sp.into_iter().map(|(a, b)| (a + base, b + base)));
        layers.extend(l);
    }
    // A conservative bound per **stand**, so the pair loop below stays the O(n²) it was
    // before layers instead of O(n² · layers²): no layer of a stand can shade above the
    // stand's own highest layer top, or outside its widest layer's footprint. Skipping
    // on the bound changes no result — it only avoids opening a stand whose every layer
    // would have been rejected.
    let envelope: Vec<(f64, f64)> = span
        .iter()
        .map(|&(from, to)| {
            layers[from as usize..to as usize]
                .iter()
                .fold((f64::NEG_INFINITY, 0.0f64), |(t, r), l| {
                    (t.max(l.top), r.max(l.radius))
                })
        })
        .collect();
    let width = view.config.width as f64;
    let z_period = view.config.wrap().metres(1.0).z_m;
    // Only a stand whose widest footprint can reach a receiver's column can shade it, so
    // each receiver walks the stands filed under its own bucket instead of every stand
    // in the world. The buckets hold stand indices in ascending order, which is the order
    // the full sweep visited them in: the same factors multiply in the same order, and
    // the result is the full sweep's to the bit (`the_bucketed_light_is_the_full_sweep`).
    cubarium_voxel::voxel_seq_next!(spots, "light.index");
    let index = ShadeIndex::build(
        stands,
        &cand,
        &envelope,
        view.config.wrap(),
        threads,
    );

    cubarium_voxel::voxel_seq_next!(spots, "light.sky");
    // The sky first, in one pass: it is the one read that fills a cache.
    // The open sky by place in `mine` on a spread step (by stand on the whole one).
    let open: Vec<f64> = if act.is_all() {
        sky_all(sky, &view, stands, threads)
    } else {
        sky_sites(sky, &view, mine.len(), |m| stands[mine[m] as usize].site, threads)
    };
    // **The ground-cover field as shade on the stands of its faces** (GROUNDCOVER-2, plan
    // 3.3.8): each field receiver's layers at its face, their optical depth times the
    // stock's cover (Beer–Lambert on the face's mean leaf area), in face order. A stand on a
    // field cell — a woody recruit — is shaded by the sward in every layer the sward's band
    // reaches, by the same band law as any taller layer, and not once its crown is above
    // it; the field never shades another cell or itself.
    cubarium_voxel::voxel_seq_next!(spots, "light.field_shade");
    let mut field_shade: Vec<(Site, Shade)> = Vec::new();
    if field_cover.len() == field.len() {
        let mut one: Vec<Shade> = Vec::new();
        for (r, &c) in field.iter().zip(field_cover) {
            one.clear();
            shade_layers_into(config, r, voxel_m, &mut one);
            let c = c.clamp(0.0, 1.0);
            field_shade.extend(one.drain(..).map(|l| (r.site, Shade { depth: l.depth * c, ..l })));
        }
    }
    let field_shade = &field_shade[..];
    // The light on one receiver's own layers `mine`, from the open sky `open` and every
    // other stand's taller layers over it; `skip` is the receiver's own index among
    // `stands` (none for a field receiver, which is no stand). A stand also reads the
    // field's layers on its own face.
    let shaded = |stand: &Stand, mine: &[Shade], open: f64, skip: usize, saprotroph: bool| -> f64 {
        let on_face = if skip == usize::MAX || field_shade.is_empty() {
            &field_shade[..0]
        } else {
            let lo = field_shade.partition_point(|(s, _)| *s < stand.site);
            let hi = lo + field_shade[lo..].partition_point(|(s, _)| *s == stand.site);
            &field_shade[lo..hi]
        };
        let near = index.near(stand.site);
        let total: f64 = mine.iter().map(|l| l.stock).sum();
        let weight_by_stock = total > 0.0;
        let mut l = 0.0;
        let mut weighed = 0.0;
        for layer in mine {
            let w = if weight_by_stock {
                layer.stock
            } else {
                layer.share
            };
            if !(w > 0.0) {
                continue;
            }
            let mut depth = 0.0;
            for c in near {
                if c.j as usize == skip || c.top < layer.top {
                    continue;
                }
                if stands[c.j as usize].site == stand.site
                    && !saprotroph
                    && !same_face_shades(&stands[c.j as usize], stand)
                {
                    continue;
                }
                let sx = wrapped_delta(c.x, layer.x, width);
                let sz = wrapped_delta(c.z, layer.z, z_period);
                if sx * sx + sz * sz > c.radius * c.radius {
                    continue;
                }
                let (from, to) = span[c.l as usize];
                for above in &layers[from as usize..to as usize] {
                    let f = shade_share(above.band(), layer.band());
                    if !(f > 0.0) {
                        continue;
                    }
                    let dx = wrapped_delta(above.x, layer.x, width);
                    let dz = wrapped_delta(above.z, layer.z, z_period);
                    if dx * dx + dz * dz > above.radius * above.radius {
                        continue;
                    }
                    depth += f * above.depth;
                }
            }
            for (_, above) in on_face {
                if above.top < layer.top {
                    continue;
                }
                let f = shade_share(above.band(), layer.band());
                if f > 0.0 {
                    depth += f * above.depth;
                }
            }
            let here = open * (-depth).exp();
            l += w * here;
            weighed += w;
        }
        if weighed > 0.0 { l / weighed } else { open }
    };
    // Receiver `i` (a stand index) with its open sky.
    let receive = |i: usize, open: f64| -> f64 {
        let stand = &stands[i];
        // A saprotroph earns nothing from light, so what it reads is its **exposure**
        // (GLOWCAP-2, [`SpeciesConfig::sun_mycelium_loss_per_s`]): the share of the open sun
        // that reaches its cap, raw, with its own face's plant over it as well — a cap
        // under the leaves of the plant it shares a face with is in that plant's shade.
        // A face's plant and its fungus never shade each other otherwise (`FaceLayer`); a
        // face's two plants do, by the same law as any other pair (CONTEST). The weights
        // are where this stand's tissue is; a stand with no foliage left is assessed at its
        // layers' capacities instead (its income is zero either way, `A ∝ P`).
        let saprotroph = config.species(stand.species).trophic == Trophic::Saprotroph;
        let own = local_of(i).map_or((0, 0), |l| span[l]);
        let mine = &layers[own.0 as usize..own.1 as usize];
        let l = shaded(stand, mine, open, i, saprotroph);
        if saprotroph {
            l
        } else {
            light_response(config.species(stand.species), l)
        }
    };
    cubarium_voxel::voxel_seq_next!(spots, "light.receivers");
    let lit = if act.is_all() {
        for_chunks(
            stands.len(),
            threads,
            &mut Vec::new(),
            || (),
            |r, _| r.map(|i| receive(i, open[i])).collect::<Vec<f64>>(),
        )
        .concat()
    } else {
        for_chunks(
            mine.len(),
            threads,
            &mut Vec::new(),
            || (),
            |r, _| r.map(|m| receive(mine[m] as usize, open[m])).collect::<Vec<f64>>(),
        )
        .concat()
    };
    // The ground-cover field's receivers ([`crate::groundcover`]): each read at its own
    // layer bands like a stand, shaded by every stand's taller layers (the individual
    // crowns), never by another cell or itself. The sky is read once per distinct face.
    cubarium_voxel::voxel_seq_next!(spots, "light.field_receivers");
    let field_lit = if field.is_empty() {
        Vec::new()
    } else {
        // Each receiver's face: the run of equal sites it lies in.
        let mut faces: Vec<Site> = Vec::new();
        let face_of: Vec<u32> = field
            .iter()
            .map(|r| {
                if faces.last() != Some(&r.site) {
                    faces.push(r.site);
                }
                faces.len() as u32 - 1
            })
            .collect();
        let face_sky = sky_sites(sky, &view, faces.len(), |i| faces[i], threads);
        // PAR-START: the receivers in contiguous runs on the compute pool, joined in order.
        let raw: Vec<f64> = for_chunks(field.len(), threads, &mut Vec::new(), Vec::new, |range, mine: &mut Vec<Shade>| {
            range
                .map(|i| {
                    let r = &field[i];
                    mine.clear();
                    shade_layers_into(config, r, voxel_m, mine);
                    shaded(r, mine, face_sky[face_of[i] as usize], usize::MAX, false)
                })
                .collect::<Vec<f64>>()
        })
        .concat();
        crate::groundcover::respond(config, field, raw)
    };
    // Glassfilm (`film.rs`): the open sky over each film site times what every foliage
    // layer above the face and over it lets through, the same sweep a stand's layer gets.
    // The film lies on the face: a layer shades it when its top is above `site.y`.
    cubarium_voxel::voxel_seq_next!(spots, "light.film");
    if film.is_empty() {
        return (lit, Vec::new(), field_lit);
    }
    let film_sky = sky_sites(sky, &view, film.len(), |i| film[i], threads);
    let film_open = film
        .iter()
        .zip(film_sky)
        .map(|(site, open)| {
            let (x, z, top) = (site.x as f64, site.z as f64, site.y as f64);
            let mut depth = 0.0;
            for c in index.near(*site) {
                if c.top < top {
                    continue;
                }
                let sx = wrapped_delta(c.x, x, width);
                let sz = wrapped_delta(c.z, z, z_period);
                if sx * sx + sz * sz > c.radius * c.radius {
                    continue;
                }
                let (from, to) = span[c.l as usize];
                for above in &layers[from as usize..to as usize] {
                    // The film is a sheet on the face: a band of no thickness at `y`.
                    let f = shade_share(above.band(), [top, top]);
                    if !(f > 0.0) {
                        continue;
                    }
                    let dx = wrapped_delta(above.x, x, width);
                    let dz = wrapped_delta(above.z, z, z_period);
                    if dx * dx + dz * dz > above.radius * above.radius {
                        continue;
                    }
                    depth += f * above.depth;
                }
            }
            open * (-depth).exp()
        })
        .collect();
    (lit, film_open, field_lit)
}

/// Columns per side of one [`ShadeIndex`] bucket.
const SHADE_BUCKET: u32 = 2;

/// One stand filed under a bucket: its index and the envelope the sweep tests first,
/// packed so a receiver streams its bucket without chasing into the layers.
#[derive(Clone, Copy)]
struct Candidate {
    j: u32,
    /// Its place in the step's candidate list (PLANT-SPREAD D; `j` on the whole step).
    l: u32,
    top: f64,
    x: f64,
    z: f64,
    radius: f64,
}

/// Every stand filed under each bucket of `SHADE_BUCKET²` columns that its widest layer's
/// footprint reaches, in ascending stand order: a superset of the stands that can shade any
/// receiver in that bucket, and exactly the stands the full sweep would not have skipped
/// on its envelope test. Stored flat (CSR) per **segment** of bucket rows: bucket `b` of a
/// segment holds `stands[start[b]..start[b + 1]]`. The segments are built side by side,
/// each walking every stand in order and filing only its own rows, so a bucket's stands are
/// the one-segment build's, in the same order.
struct ShadeIndex {
    nbx: usize,
    /// Bucket rows per segment.
    rows: usize,
    segments: Vec<ShadeSegment>,
}

/// One segment of a [`ShadeIndex`]: its buckets' stands, CSR.
struct ShadeSegment {
    start: Vec<u32>,
    stands: Vec<Candidate>,
}

impl ShadeIndex {
    fn build(
        stands: &StandStore,
        cand: &[u32],
        envelope: &[(f64, f64)],
        wrap: cubarium_voxel::Wrap,
        threads: usize,
    ) -> ShadeIndex {
        let (width, depth) = (wrap.width, wrap.depth);
        let b = SHADE_BUCKET as usize;
        let nbx = (width as usize).div_ceil(b).max(1);
        let nbz = (depth as usize).div_ceil(b).max(1);
        // One segment on one thread; with more, twice as many as threads, so an uneven
        // row does not hold the rest up. Small plains are not worth splitting.
        let segments = if chunk_count(cand.len(), threads) > 1 {
            (2 * threads).min(nbz)
        } else {
            1
        };
        let rows = nbz.div_ceil(segments);
        let segments = nbz.div_ceil(rows);
        let segments = par_map(segments, threads, |seg| {
            let lo = seg * rows;
            let hi = ((seg + 1) * rows).min(nbz);
            ShadeSegment::build(stands, cand, envelope, wrap, nbx, lo..hi)
        });
        ShadeIndex {
            nbx,
            rows,
            segments,
        }
    }

    /// The stands filed under `site`'s bucket, ascending.
    fn near(&self, site: Site) -> &[Candidate] {
        let b = SHADE_BUCKET as usize;
        let bz = site.z as usize / b;
        let seg = &self.segments[bz / self.rows];
        let k = (bz % self.rows) * self.nbx + site.x as usize / b;
        &seg.stands[seg.start[k] as usize..seg.start[k + 1] as usize]
    }
}

impl ShadeSegment {
    /// The buckets of rows `bz`, from every stand in ascending order.
    fn build(
        stands: &StandStore,
        cand: &[u32],
        envelope: &[(f64, f64)],
        wrap: cubarium_voxel::Wrap,
        nbx: usize,
        bz: std::ops::Range<usize>,
    ) -> ShadeSegment {
        let b = SHADE_BUCKET as usize;
        let w = i64::from(wrap.width.max(1));
        let buckets = bz.len() * nbx;
        // (bucket, stand) for every bucket of these rows a stand's footprint touches,
        // generated in ascending stand order. A footprint of radius `r` cells holds the
        // receiver columns at integer offsets `|dx|, |dz| <= floor(r)` — the envelope test
        // compares integer offsets against `r²` — with both periodic axes wrapped.
        let mut pairs: Vec<(u32, u32)> = Vec::new();
        let mut seen = vec![u32::MAX; nbx];
        let mut xs: Vec<usize> = Vec::with_capacity(nbx);
        for (j, &si) in cand.iter().enumerate() {
            let stand = &stands[si as usize];
            let (top, radius) = envelope[j];
            // A stand with no foliage layer shades nothing: the sweep skips it on `top`.
            if top == f64::NEG_INFINITY {
                continue;
            }
            let reach = if radius.is_finite() {
                radius.max(0.0).floor() as i64
            } else {
                w
            };
            let mut zs: Vec<usize> = wrap.z_span(stand.site.z, reach as u32).runs().into_iter()
                .filter(|run| !run.is_empty())
                .flat_map(|run| run.start as usize / b..=(run.end - 1) as usize / b)
                .filter(|row| bz.contains(row)).collect();
            zs.sort_unstable();
            zs.dedup();
            xs.clear();
            if 2 * reach + 1 >= w {
                xs.extend(0..nbx);
            } else {
                let x0 = i64::from(stand.site.x);
                for cx in x0 - reach..=x0 + reach {
                    let bx = (cx.rem_euclid(w) as usize) / b;
                    if seen[bx] != j as u32 {
                        seen[bx] = j as u32;
                        xs.push(bx);
                    }
                }
            }
            for row in zs {
                for &bx in &xs {
                    pairs.push((((row - bz.start) * nbx + bx) as u32, j as u32));
                }
            }
        }
        // A stable counting sort by bucket keeps each bucket's stands ascending.
        let mut start = vec![0u32; buckets + 1];
        for &(k, _) in &pairs {
            start[k as usize + 1] += 1;
        }
        for k in 0..buckets {
            start[k + 1] += start[k];
        }
        let mut fill = start.clone();
        let blank = Candidate {
            j: 0,
            l: 0,
            top: 0.0,
            x: 0.0,
            z: 0.0,
            radius: 0.0,
        };
        let mut filed = vec![blank; pairs.len()];
        for &(k, l) in &pairs {
            let (top, radius) = envelope[l as usize];
            let j = cand[l as usize];
            let site = stands[j as usize].site;
            filed[fill[k as usize] as usize] = Candidate {
                j,
                l,
                top,
                x: site.x as f64,
                z: site.z as f64,
                radius,
            };
            fill[k as usize] += 1;
        }
        ShadeSegment {
            start,
            stands: filed,
        }
    }
}

/// `f(0..k)` over up to `threads` workers of the compute pool (the `parallel` feature), in
/// index order.
pub(crate) fn par_map<T: Send + 'static>(k: usize, threads: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    #[cfg(feature = "parallel")]
    if threads > 1 && k > 1 {
        let pool = bevy_tasks::ComputeTaskPool::get_or_init(|| {
            bevy_tasks::TaskPoolBuilder::new()
                .num_threads(threads)
                .build()
        });
        let f = &f;
        let mut parts: Vec<(usize, T)> = pool.scope(|scope| {
            for i in 0..k {
                scope.spawn(async move { (i, f(i)) });
            }
        });
        parts.sort_by_key(|&(i, _)| i);
        return parts.into_iter().map(|(_, t)| t).collect();
    }
    let _ = threads;
    (0..k).map(f).collect()
}

/// One foliage layer as the shade model sees it: where its top is, what it covers, and
/// what it holds.
struct Shade {
    x: f64,
    z: f64,
    /// The band's **bottom**, in voxels above the world floor.
    bottom: f64,
    /// The band's **top**, in voxels above the world floor. For a `[0, 1.0]` layer this
    /// is `site.y + crown_height(wood)`: the pre-layer crown top, unchanged.
    top: f64,
    /// Radius in **cells**, for the footprint test.
    radius: f64,
    stock: f64,
    share: f64,
    /// The layer's optical depth ([`crate::layers::StandLayer::optical_depth`]): a layer
    /// under it gets `exp(−depth · share)`, the share by [`crate::layers::shade_share`].
    depth: f64,
}

impl Shade {
    /// The band, `[bottom, top]`.
    #[inline]
    fn band(&self) -> [f64; 2] {
        [self.bottom, self.top]
    }
}

/// A stand's foliage layers as the shade model sees them, appended to `out`.
///
/// The light rule (Wrysk 2026-12-14, [`FloraConfig::porous_crowns`] off): a layer's depth is
/// its whole leaf area's, `k_ext · LAI`, the porosity left out; on, the layer's own
/// [`crate::StandLayer::optical_depth`], `k_ext · (1 − porosity) · LAI`.
fn shade_layers_into(config: &FloraConfig, stand: &Stand, voxel_m: f64, out: &mut Vec<Shade>) {
    let whole = (!config.porous_crowns).then(|| config.depth_per_stock_m2(config.species(stand.species)));
    out.extend(
        crate::layer_iter(config, stand, voxel_m)
            .filter(|l| l.kind.bears_foliage())
            .map(|l| Shade {
                x: stand.site.x as f64,
                z: stand.site.z as f64,
                bottom: l.band_v[0],
                top: l.band_v[1],
                radius: l.radius_v,
                stock: l.stock,
                share: l.share,
                depth: whole.map_or(l.optical_depth, |k| k * l.stock / l.area_m2),
            }),
    );
}

/// `L_eff = L (1 + light_half) / (L + light_half)`: a species with a small `light_half`
/// earns nearly its full income in shade, one with a large value needs open sky.
pub(crate) fn light_response(sc: &SpeciesConfig, l: f64) -> f64 {
    let half = sc.light_half.max(0.0);
    if l <= 0.0 {
        return 0.0;
    }
    if l + half <= 0.0 {
        return 1.0;
    }
    l * (1.0 + half) / (l + half)
}

fn wrapped_delta(a: f64, b: f64, period: f64) -> f64 {
    let mut d = a - b;
    if period <= 0.0 { return d; }
    while d > period * 0.5 {
        d -= period;
    }
    while d < -period * 0.5 {
        d += period;
    }
    d
}

/// `wrap.dz(z0, z).abs()` for a row `z` on the world, without its division: `z - z0` lies
/// within one depth of nought, so one fold by a whole depth is all a torus needs.
#[inline]
fn near_dz(wrap: cubarium_voxel::Wrap, z0: i64, z: u32) -> i64 {
    let d = i64::from(z) - z0;
    let n = i64::from(wrap.depth);
    let d = if !wrap.wrap_z {
        d
    } else if 2 * d > n {
        d - n
    } else if 2 * d < -n {
        d + n
    } else {
        d
    };
    d.abs()
}

#[cfg(test)]
mod near_dz_tests {
    use super::near_dz;
    use cubarium_voxel::Wrap;

    /// Every pair of rows on small rings and tori, odd and even depths: the wrap's own
    /// distance.
    #[test]
    fn near_dz_is_the_wraps_distance() {
        for depth in [1u32, 2, 3, 7, 8, 33] {
            for wrap_z in [false, true] {
                let wrap = Wrap { width: 5, depth, wrap_z };
                for z0 in 0..depth {
                    for z in 0..depth {
                        assert_eq!(near_dz(wrap, i64::from(z0), z), wrap.dz(i64::from(z0), i64::from(z)).abs(), "depth {depth} torus {wrap_z} {z0}->{z}");
                    }
                }
            }
        }
    }
}

// -------------------------------------------------------------------- 5. water

/// What one stand got, the moisture factor its income reads, and how waterlogged its
/// root box was — all three off the one pre-withdrawal read.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Drink {
    pub(crate) moisture: f64,
    pub(crate) taken_m3: f64,
    /// The fraction of the root box's voxels at or above the species' `saturated_pore`.
    pub(crate) saturated: f64,
    /// The stand's darkness ([`SpeciesConfig::darkness`] of its terrain sky): what its
    /// moisture read the cave damp at, and what its seep income is paid at. Zero for a
    /// species with no dark habitat.
    pub(crate) darkness: f64,
    /// The root box's mean **available water** (0 at the wilting point, 1 at field
    /// capacity; the cave damp included), what `μ` is the ramp of: curing reads it. Zero
    /// for an empty box.
    pub(crate) available: f64,
    /// A rootstock species ([`SpeciesConfig::rootstock_after_s`]) out of its water band
    /// ([`in_water_band`]): its clock toward die-back runs. False for every other species.
    pub(crate) out_of_band: bool,
}

/// [`Flora::drink`]'s slot: the scratch, kept between ticks so a tick does not allocate
/// and zero a world-sized array (it was a thread-local; the overlapped tick runs the plant
/// step on whichever pool worker the executor picks, and one copy per worker is one
/// world-sized array per worker). **Not state**: a clone starts empty and a debug print
/// names it.
#[derive(Default)]
pub(crate) struct DrinkSlot(pub(crate) DrinkScratch);

impl Clone for DrinkSlot {
    fn clone(&self) -> DrinkSlot {
        DrinkSlot::default()
    }
}

impl std::fmt::Debug for DrinkSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DrinkSlot")
    }
}

/// Per-cell demand totals, what each touched cell gave up, and which cells were touched.
/// All zero between ticks, except while a planned drink waits for its settle.
#[derive(Default)]
pub(crate) struct DrinkScratch {
    /// `[total asked, accepted]` per cell, side by side so one read fetches both. Under a
    /// plan, "accepted" is what the read copy could give: the plan.
    cell: DrinkCells,
    /// One per chunk of stands, reused tick to tick: the chunks of slice `chunk_slice`.
    chunks: Vec<DrinkChunk>,
    /// PLANT-SPREAD: every other slice's chunks (their root boxes), parked by slice.
    parked: Vec<Vec<DrinkChunk>>,
    chunk_slice: usize,
    /// How many of `chunks` the last drink used.
    used: usize,
    /// The latticevines' (voxel, vine index, wanted), in vine order, and their box scratch.
    vine_wants: Vec<(u32, u32, f64)>,
    /// Where the faces' wall-cell wants begin in `vine_wants` ([`crate::cover::drink_wants`]).
    vine_seep_from: usize,
    vine_box: Vec<usize>,
    vine_drinkable: Vec<f64>,
    /// The ground-cover field's (voxel, flat stock index, wanted), in field order, and who
    /// each index names (`(site, species)`), read in the step's prep; what each got.
    field_wants: Vec<(u32, u32, f64)>,
    field_ids: Vec<(Site, crate::Species)>,
    /// GC-PERF: each stock's cell slot when its wants were read: where [`crate::groundcover::credit`]
    /// looks first (it checks the slot still holds the stock's site).
    field_slots: Vec<u32>,
    field_got: Vec<f64>,
    /// A planned drink is waiting for [`settle_drink`].
    pub(crate) pending: bool,
    /// Under a plan, who the vine indices in the wants were when it was made: each vine's
    /// id (each chunk keeps its stands', [`DrinkChunk::idents`]). The rest of the tick grows,
    /// kills and germinates, so an index is only a name through these.
    vine_ids: Vec<u64>,
    /// The settle's cells that gave less than planned, `(voxel, got)`, ascending.
    short: Vec<(u32, f64)>,
    /// The settle's receipts, one per withdrawn voxel, ascending.
    receipts: Vec<f64>,
    /// The batched withdrawal's `(voxel, volume)` list, ascending, and what each gave.
    batch: Vec<(usize, f64)>,
    gave: Vec<f64>,
    /// Under a plan, the batch positions bounded below their plan by the live world.
    bounded: Vec<u32>,
    /// **The bigger plant drinks first** ([`FloraConfig::bigger_drinks_first`]): per
    /// [`DRINK_BAND`], each stand's want in a voxel two or more stands' wants share, sorted
    /// by voxel and then by the stand's place in the drink. Ordered at the read; empty with
    /// the knob off, which [`stand_take`] reads as the proportional split.
    shared: Vec<Vec<Shared>>,
}

/// One stand's want in a voxel other stands' wants share ([`DrinkScratch::shared`]).
#[derive(Clone, Copy, Debug)]
struct Shared {
    voxel: u32,
    /// The stand's place among the drink's active stands (its chunk's start plus its index
    /// in the chunk): the same at any thread count.
    pos: u32,
    /// The wants of the voxel's stands before it in the order (more wood, then lower id).
    ahead: f64,
    /// All the voxel's stands' wants, summed in that order.
    stands: f64,
}

/// What one stand's `want` takes of a voxel that gave `got` against `total` asked, and what
/// counts as received for its income ([`FloraConfig::income_follows_drink`]): `(take, paid)`.
/// A voxel that gave all that was asked pays every want in full, whatever the rounding of
/// its share; its share is today's proportional one. Otherwise a stand alone among stands
/// takes its proportional share; stands that share it take the stands' proportional share of
/// the voxel (the vines and the field keep theirs) in their order, each its want until that
/// is spent.
fn stand_take(got: f64, want: f64, total: f64, shared: Option<&Shared>) -> (f64, f64) {
    let proportional = split_proportional(got, want, total);
    if got >= total {
        return (proportional, want);
    }
    let take = match shared {
        None => proportional,
        Some(s) => (split_proportional(got, s.stands, total) - s.ahead).clamp(0.0, want),
    };
    (take, take)
}

/// The want of the stand at `pos` in `voxel`, if stands share that voxel ([`Shared`]).
fn shared_at(shared: &[Vec<Shared>], voxel: u32, pos: u32) -> Option<&Shared> {
    let band = shared.get(voxel as usize / DRINK_BAND)?;
    band.binary_search_by_key(&(voxel, pos), |e| (e.voxel, e.pos)).ok().map(|k| &band[k])
}

/// Cells per **band** of the drink's per-cell scratch: the wants are filed by band as they
/// are read, so the per-voxel totals and the plan split over bands, and a stand's shares
/// are credited band by band. A fixed partition, the same at every thread count; a
/// multiple of 64, so key preparation uses whole words of a bounded stack bitset.
const DRINK_BAND: usize = 1 << 14;

/// What one chunk of stands read out of its root boxes.
#[derive(Default)]
struct DrinkChunk {
    /// The chunk's own stands' [`Drink`]s, in stand order.
    out: Vec<Drink>,
    /// Their stand indices, ascending; a want names its stand by its place here.
    ids: Vec<u32>,
    /// Under a plan, each one's site and identity as planned, for the settle's debit.
    idents: Vec<(Site, u64)>,
    /// (voxel, stand, wanted) per [`DRINK_BAND`] of voxels, each in stand order.
    bands: Vec<Vec<(u32, u32, f64)>>,
    drinkable: Vec<f64>,
    roots: RootGeometry,
    /// Each stand's `[asked, paid]` over its voxels, summed in the split's order
    /// ([`stand_take`]): what its income reads with [`FloraConfig::income_follows_drink`].
    paid: Vec<[f64; 2]>,
}

/// Soil coordinates only, invalidated by the world's runtime identity and terrain
/// revision. Water and material constants are read afresh on every plant step.
#[derive(Default)]
struct RootGeometry {
    dims: (u32, u32, u32, bool),
    terrain: Option<(u64, u64)>,
    boxes: Vec<RootCoords>,
}

struct RootCoords {
    site: Site,
    depth: u32,
    radius: u32,
    cells: Vec<usize>,
}

/// **A stand's root box now**, `(depth, radius)` in voxels ([`FloraConfig::roots_grow`]):
/// for an upright plant, the species' box scaled by its crown, `f = R(wood) / R(wood_max)`
/// ([`SpeciesConfig::crown_radius_m_at`]): depth `rooting_depth · f` to the nearest voxel,
/// at least the support row; radius the larger of `rooting_radius · f` and the crown radius
/// now in voxels, each to the nearest voxel, so the roots reach at least the ground under
/// the crown (Wrysk 2026-12-14). A grown vaulttree reaches its 1.85 m crown edge, not the
/// species' 0.5 m box; a siphonreed, whose crown is narrower than its box, keeps its box; a
/// lanternberry seedling, whose crown is capped at 0.125 m of its grown 0.4375 m, reaches
/// under a third of its box each way. Ground cover, fungi, a species with no crown, and
/// every stand with the knob off: the species' box.
pub(crate) fn root_dims(config: &FloraConfig, stand: &Stand) -> (u32, u32) {
    let sc = config.species(stand.species);
    let full = (sc.rooting_depth, sc.rooting_radius);
    if !config.roots_grow || !crate::room::takes_room(config, stand) {
        return full;
    }
    let grown = sc.crown_radius_m_at(sc.wood_max);
    let f = sc.crown_radius_m_at(stand.wood) / grown;
    if !(grown > 0.0) || !f.is_finite() {
        return full;
    }
    let f = f.clamp(0.0, 1.0);
    let nearest = |n: u32| ((f64::from(n) * f + 0.5).floor() as u32).min(n);
    let crown = sc.crown_radius(stand.wood, config.voxel_m);
    let under_crown = if crown.is_finite() { (crown + 0.5).floor().max(0.0) as u32 } else { 0 };
    (nearest(sc.rooting_depth).max(sc.rooting_depth.min(1)), nearest(sc.rooting_radius).max(under_crown))
}

impl RootCoords {
    fn matches(&self, stand: &Stand, dims: (u32, u32)) -> bool {
        self.site == stand.site && (self.depth, self.radius) == dims
    }

    fn new(view: &VoxelView<'_>, stand: &Stand, (depth, radius): (u32, u32)) -> Self {
        let c = view.config;
        let site = stand.site;
        let span = depth.min(site.y + 1);
        let mut cells = Vec::new();
        if span > 0 {
            let width = c.width as usize;
            let xs = c.wrap().x_span(site.x, radius);
            // The span's own columns, the whole ring once when the box is wider than the ring,
            // so no voxel is in a box twice (the ordered split keys each want by its voxel).
            let west = xs.start as usize;
            let row_len = xs.len as usize;
            for z in c.wrap().z_span(site.z, radius).iter() {
                for y in site.y + 1 - span..=site.y {
                    let row = (y as usize * c.depth as usize + z as usize) * width;
                    let mut x = west;
                    for _ in 0..row_len {
                        if view.material[row + x] == Material::Soil {
                            cells.push(row + x);
                        }
                        x += 1;
                        if x == width {
                            x = 0;
                        }
                    }
                }
            }
        }
        Self {
            site,
            depth,
            radius,
            cells,
        }
    }
}

impl RootGeometry {
    fn sync(&mut self, view: &VoxelView<'_>, config: &FloraConfig, all: &StandStore, mine: &[u32]) {
        let stands = || mine.iter().map(|&i| &all[i as usize]);
        let c = view.config;
        let dims = (c.width, c.height, c.depth, c.wrap().wrap_z);
        let terrain = view.terrain_cache_key();
        #[cfg(feature = "profile")]
        let _reader_timer = (self.terrain.is_some() && self.terrain != terrain).then(|| {
            let mut t = cubarium_voxel::profile::reader_timer(cubarium_voxel::profile::Reader::RootBoxes);
            t.whole();
            t
        });
        if self.dims != dims || terrain.is_none() || self.terrain != terrain {
            self.boxes.clear();
            self.dims = dims;
            self.terrain = terrain;
        }
        if self.boxes.len() == mine.len()
            && self
                .boxes
                .iter()
                .zip(stands())
                .all(|(b, s)| b.matches(s, root_dims(config, s)))
        {
            return;
        }
        // Both lists are site sorted. Move surviving boxes, including their allocations,
        // rather than copying their coordinates when births shift the stand indices.
        let mut old = std::mem::take(&mut self.boxes).into_iter().peekable();
        self.boxes.reserve(mine.len());
        for stand in stands() {
            let dims = root_dims(config, stand);
            while old.peek().is_some_and(|b| b.site < stand.site) {
                old.next();
            }
            let reused = if old.peek().is_some_and(|b| b.site == stand.site) {
                old.next().filter(|b| b.matches(stand, dims))
            } else {
                None
            };
            self.boxes
                .push(reused.unwrap_or_else(|| RootCoords::new(view, stand, dims)));
        }
    }
}

fn read_root_coords(
    view: &VoxelView<'_>,
    roots: &RootCoords,
    saturated_pore: f64,
    drinkable: &mut Vec<f64>,
) -> (f64, f64, usize) {
    drinkable.clear();
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::add(
        cubarium_voxel::profile::Count::BoxVoxels,
        u64::from(roots.depth.min(roots.site.y + 1))
            * u64::from(2 * roots.radius + 1)
            * u64::from(2 * roots.radius + 1),
    );
    let mats = &view.config.materials;
    let m = Material::Soil;
    let (wp, cap) = (mats.wilting_point(m), mats.pore_capacity(m));
    let w = (mats.field_capacity(m) - wp).max(0.0) * cap;
    let volume = view.config.voxel_volume();
    let (mut water, mut band, mut saturated) = (0.0, 0.0, 0);
    for &i in &roots.cells {
        let pore = view.pore(i);
        water += available_water(mats, m, pore) * w;
        band += w;
        saturated += usize::from(pore >= saturated_pore);
        drinkable.push((pore - wp).max(0.0) * cap * volume);
    }
    (water, band, saturated)
}

impl DrinkChunk {
    /// Every want of the chunk, band by band.
    fn wants(&self) -> impl Iterator<Item = &(u32, u32, f64)> {
        self.bands.iter().flatten()
    }
}

/// Sorted sparse totals per band. Keys are prepared before summation; lookup never
/// changes the order in which demands or receipts are added.
#[derive(Default)]
struct DrinkCells(Vec<Vec<(usize, [f64; 2])>>);

impl std::ops::Index<usize> for DrinkCells {
    type Output = [f64; 2];
    fn index(&self, v: usize) -> &Self::Output {
        let band = &self.0[v / DRINK_BAND];
        &band[band.binary_search_by_key(&v, |p| p.0).expect("prepared drink cell")].1
    }
}
impl std::ops::IndexMut<usize> for DrinkCells {
    fn index_mut(&mut self, v: usize) -> &mut Self::Output {
        let band = &mut self.0[v / DRINK_BAND];
        let k = band.binary_search_by_key(&v, |p| p.0).expect("prepared drink cell");
        &mut band[k].1
    }
}

fn for_bands<T: Send, F>(bands: &mut [Vec<T>], threads: usize, f: F)
where
    F: Fn(usize, &mut Vec<T>) + Sync,
{
    #[cfg(feature = "parallel")]
    if threads > 1 && bands.len() > 1 {
        let pool = bevy_tasks::ComputeTaskPool::get_or_init(|| {
            bevy_tasks::TaskPoolBuilder::new().num_threads(threads).build()
        });
        let per = bands.len().div_ceil(4 * threads);
        let f = &f;
        pool.scope(|scope| {
            for (group, bands) in bands.chunks_mut(per).enumerate() {
                scope.spawn(async move {
                    for (b, band) in bands.iter_mut().enumerate() {
                        f(group * per + b, band);
                    }
                });
            }
        });
        return;
    }
    let _ = threads;
    for (b, band) in bands.iter_mut().enumerate() {
        f(b, band);
    }
}

impl DrinkScratch {
    fn fit(&mut self, cells: usize) {
        self.cell.0.resize_with(cells.div_ceil(DRINK_BAND), Vec::new);
    }
}

/// One root box read once for everything [`drink`] needs from it, a stand's or a
/// latticevine's: the box's soil voxels into `box_`, each one's [`drinkable_m3`] into
/// `drinkable`, and the `(water, band, saturated)` sums [`mean_available`] and
/// [`saturated_fraction`] take over the same box (a cell counts as saturated at
/// `saturated_pore` and above) — the same arithmetic in the same order, one pass instead
/// of four.
pub(crate) fn read_root_box(
    view: &VoxelView<'_>,
    site: Site,
    rooting_depth: u32,
    rooting_radius: u32,
    saturated_pore: f64,
    box_: &mut Vec<usize>,
    drinkable: &mut Vec<f64>,
) -> (f64, f64, usize) {
    box_.clear();
    drinkable.clear();
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::add(
        cubarium_voxel::profile::Count::BoxVoxels,
        u64::from(rooting_depth.min(site.y + 1))
            * u64::from(2 * rooting_radius + 1)
            * u64::from(2 * rooting_radius + 1),
    );
    let (mut water, mut band, mut saturated) = (0.0, 0.0, 0usize);
    let c = view.config;
    let span = rooting_depth.min(site.y + 1);
    if span == 0 {
        return (water, band, saturated);
    }
    // A root box holds soil cells only, so every cell's material constants are soil's:
    // the same numbers the per-cell reads took, looked up once.
    let m = Material::Soil;
    let mats = &c.materials;
    let (wp, cap) = (mats.wilting_point(m), mats.pore_capacity(m));
    let w = (mats.field_capacity(m) - wp).max(0.0) * cap;
    let volume = c.voxel_volume();
    // [`root_box_dims_into`]'s walk, reading each soil cell as it is found: the same
    // cells in the same order, one pass instead of two.
    let y_lo = site.y + 1 - span;
    let width = c.width as usize;
    let xs = c.wrap().x_span(site.x, rooting_radius);
    // The span's own columns, the whole ring once when the box is wider than the ring.
    let x_west = xs.start as usize;
    let row_len = xs.len as usize;
    for z in c.wrap().z_span(site.z, rooting_radius).iter() {
        for y in y_lo..=site.y {
            let row = (y as usize * c.depth as usize + z as usize) * width;
            let mut x = x_west;
            for _ in 0..row_len {
                let i = row + x;
                if view.material[i] == Material::Soil {
                    let pore = view.pore(i);
                    water += available_water(mats, m, pore) * w;
                    band += w;
                    if pore >= saturated_pore {
                        saturated += 1;
                    }
                    box_.push(i);
                    drinkable.push((pore - wp).max(0.0) * cap * volume);
                }
                x += 1;
                if x == width {
                    x = 0;
                }
            }
        }
    }
    (water, band, saturated)
}

/// Step 5's read for stands `range`: each one's moisture, saturation and demand, and its
/// demand shared over its box into `chunk.bands`.
fn drink_read(
    flora: &Flora,
    stand_areas: &[f64],
    sky: &[(Site, f64)],
    view: &VoxelView<'_>,
    mine: &[u32],
    chunk: &mut DrinkChunk,
    time: BodyTime,
) {
    let DrinkChunk {
        out,
        ids,
        bands,
        drinkable,
        roots,
        ..
    } = chunk;
    ids.clear();
    ids.extend_from_slice(mine);
    roots.sync(view, &flora.config, &flora.stands, mine);
    out.clear();
    // The air's cut on every demand (VPD-TRANSPIRE): `μ` and the income stay the soil's.
    let air = flora.config.transpiration_scale_of(view);
    let nb = view.config.cells().div_ceil(DRINK_BAND);
    bands.resize_with(nb, Vec::new);
    for b in bands.iter_mut() {
        b.clear();
    }
    for (k, i) in mine.iter().map(|&i| i as usize).enumerate() {
        let stand = &flora.stands[i];
        let sc = flora.config.species(stand.species);
        let dt = time.dt(stand.last_step_tick);
        let mut d = Drink::default();
        let root = &roots.boxes[k];
        let (water, band, saturated) = read_root_coords(view, root, sc.saturated_pore, drinkable);
        // `moisture_of`: the species' ramp over the box's mean available water, and an
        // empty box is a wilting one — unless it is dark and the species reads the cave
        // damp ([`SpeciesConfig::damp_available`]). The sky is the tick's memo, which the
        // light pass has filled for every stand.
        if sc.dark_sky_max > 0.0 {
            let site = stand.site;
            let sky = match sky.binary_search_by_key(&site, |e| e.0) {
                Ok(k) => sky[k].1,
                Err(_) => view.sky_visibility(site.x as i64, site.y, site.z),
            };
            d.darkness = sc.darkness(sky);
        }
        let mean = (band > 0.0).then(|| water / band);
        let available = sc.damp_available(mean, d.darkness);
        d.available = available.unwrap_or(0.0);
        d.moisture = available.map_or(0.0, |a| sc.moisture_at(a));
        // A species that needs standing water and has lost it reads
        // `μ = 0`: it earns nothing and pays its upkeep out of reserve. A rootstock
        // species reads it too under too much water, and its die-back clock runs.
        if sc.rootstock_after_s > 0.0 {
            d.out_of_band = !in_water_band(view, stand.site, sc);
            if d.out_of_band {
                d.moisture = 0.0;
            }
        } else if sc.water_depth_min_m > 0.0
            && standing_water_beside(view, stand.site) < sc.water_depth_min_m
        {
            d.moisture = 0.0;
        }
        // `saturated_fraction`: an empty box is not waterlogged.
        d.saturated = if root.cells.is_empty() {
            0.0
        } else {
            saturated as f64 / root.cells.len() as f64
        };
        out.push(d);
        let demand = (sc.transpiration_m_per_s * stand_areas[k] * d.moisture * air * dt).max(0.0);
        share_over_box(demand, &root.cells, drinkable, |v, share| {
            bands[v / DRINK_BAND].push((v as u32, k as u32, share));
        });
    }
}

/// A root's `demand` shared over its box in proportion to what each cell holds **above
/// its wilting point** — water under it is held too tightly for a root — as
/// `push(voxel, share)`. A stand's and a vine's one rule.
pub(crate) fn share_over_box(
    demand: f64,
    box_: &[usize],
    drinkable: &[f64],
    mut push: impl FnMut(usize, f64),
) {
    if demand <= 0.0 || box_.is_empty() {
        return;
    }
    let stock: f64 = drinkable.iter().sum();
    if stock <= 0.0 {
        return;
    }
    for (&v, &d) in box_.iter().zip(drinkable.iter()) {
        let share = demand * d / stock;
        if share > 0.0 {
            push(v, share);
        }
    }
}

/// **The drink's reads**: every stand's demand per voxel (with the vines' from the step's
/// prep), and each voxel's bound. [`drink_settle`] then withdraws once per voxel (or holds
/// the plan) and splits what the core accepted proportional to demand.
///
/// The demands are summed per voxel into sparse per-band totals, keyed by
/// voxel: generated stand by stand, each voxel's total adds its demands in ascending stand
/// order — the order the sort handed them over in — and the withdrawals walk the touched
/// voxels in ascending index order, as before, so every total, every withdrawal and every
/// ledger sum is the sorted sweep's to the bit. Only the order a stand's own shares are
/// added into its observational `taken_m3` differs (`the_scratch_drink_is_the_sorted_sweep`).
fn drink_reads(
    flora: &Flora,
    stand_areas: &[f64],
    sky: &[(Site, f64)],
    world: &World,
    threads: usize,
    scratch: &mut DrinkScratch,
    time: BodyTime,
    act: &Active,
) {
    debug_assert!(!scratch.pending, "a planned drink was never settled");
    scratch.fit(world.config().cells());
    // PLANT-SPREAD: each slice keeps its own chunks, so its root boxes stay cached.
    let k = act.index() as usize;
    if scratch.chunk_slice != k {
        let need = k.max(scratch.chunk_slice) + 1;
        if scratch.parked.len() < need {
            scratch.parked.resize_with(need, Vec::new);
        }
        std::mem::swap(&mut scratch.chunks, &mut scratch.parked[scratch.chunk_slice]);
        std::mem::swap(&mut scratch.chunks, &mut scratch.parked[k]);
        scratch.chunk_slice = k;
    }
    let mine = crate::spread::mine(act, &flora.spread_edits, &flora.stands);
    let DrinkScratch {
        cell,
        chunks,
        used,
        vine_wants,
        field_wants,
        shared,
        ..
    } = scratch;
    let n = mine.len();
    let view = world.view();
    for_chunks(n, threads, chunks, DrinkChunk::default, |range, chunk| {
        drink_read(flora, &stand_areas[range.clone()], sky, &view, &mine[range], chunk, time)
    });
    *used = chunk_count(n, threads);
    // Seed vine/field keys, then prepare each band's unique keys with a bounded
    // stack bitset, discarded after preparing the unique keys.
    for &(v, _, _) in vine_wants.iter().chain(field_wants.iter()) {
        cell.0[v as usize / DRINK_BAND].push((v as usize, [0.0; 2]));
    }
    let chunks = &chunks[..*used];
    for_bands(&mut cell.0, threads, |b, band| {
        // The vines and field seeded the band above. Only stands can add
        // more keys, so skip both the bitmap and the sums if nobody asked.
        if band.is_empty() && chunks.iter().all(|c| c.bands[b].is_empty()) {
            return;
        }
        let base = b * DRINK_BAND;
        let mut keys = [0u64; DRINK_BAND / 64];
        for v in band.iter().map(|p| p.0).chain(
            chunks.iter().flat_map(|c| c.bands[b].iter().map(|p| p.0 as usize))
        ) {
            let local = v - base;
            keys[local / 64] |= 1 << (local % 64);
        }
        band.clear();
        for (word, mut bits) in keys.into_iter().enumerate() {
            while bits != 0 {
                let v = base + word * 64 + bits.trailing_zeros() as usize;
                bits &= bits - 1;
                band.push((v, [0.0; 2]));
            }
        }
        // Exactly the dense path's chunk, stand, root-cell addition order.
        for chunk in chunks {
            for &(v, _, share) in &chunk.bands[b] {
                let k = band.binary_search_by_key(&(v as usize), |p| p.0).unwrap();
                band[k].1[0] += share;
            }
        }
    });
    #[cfg(feature = "profile")]
    if cubarium_voxel::profile::fine() {
        let active = cell.0.iter().filter(|band| !band.is_empty()).count();
        cubarium_voxel::profile::spot::count("n.drink.active_bands", active as u64);
        cubarium_voxel::profile::spot::count("n.drink.bands", cell.0.len() as u64);
    }
    for &(v, _, share) in vine_wants.iter().chain(field_wants.iter()) {
        cell[v as usize][0] += share;
    }
    for_bands(&mut cell.0, threads, |_, band| {
        for (v, totals) in band {
            totals[1] = totals[0].min(drinkable_m3(&view, *v)).max(0.0);
        }
    });
    // The bigger plant drinks first: each shared voxel's stands put in order once, here,
    // against the stands as read. Band by band over a fixed partition, each band's wants in
    // stand order, the order a total key: the same at any thread count.
    if flora.config.bigger_drinks_first {
        let mut starts = Vec::with_capacity(chunks.len());
        let mut at = 0u32;
        for c in chunks {
            starts.push(at);
            at += c.ids.len() as u32;
        }
        shared.resize_with(cell.0.len(), Vec::new);
        let stands = &flora.stands;
        let mine = &mine;
        for_bands(shared, threads, |b, out| {
            out.clear();
            let mut all: Vec<(u32, u32, f64)> = Vec::new();
            for (c, chunk) in chunks.iter().enumerate() {
                all.extend(chunk.bands[b].iter().map(|&(v, k, want)| (v, starts[c] + k, want)));
            }
            // Stable: within a voxel, the wants stay in stand order.
            all.sort_by_key(|e| e.0);
            let stand = |pos: u32| &stands[mine[pos as usize] as usize];
            let mut i = 0;
            while i < all.len() {
                let voxel = all[i].0;
                let j = i + all[i..].iter().take_while(|e| e.0 == voxel).count();
                if j - i >= 2 {
                    let group = &mut all[i..j];
                    group.sort_by(|a, b| {
                        let (sa, sb) = (stand(a.1), stand(b.1));
                        sb.wood.total_cmp(&sa.wood).then(sa.id.cmp(&sb.id))
                    });
                    let mut sum = 0.0;
                    for e in group.iter() {
                        sum += e.2;
                    }
                    let mut ahead = 0.0;
                    for e in group.iter() {
                        out.push(Shared { voxel, pos: e.1, ahead, stands: sum });
                        ahead += e.2;
                    }
                }
                i = j;
            }
            out.sort_unstable_by_key(|e| (e.voxel, e.pos));
        });
    } else {
        shared.clear();
    }
    #[cfg(feature = "profile")]
    if cubarium_voxel::profile::fine() {
        // ROOT-WATER's cost, in counts: stands read, their root boxes' voxels (as walked, soil
        // or not) and soil cells, the stand-voxel wants, and the voxels stands share.
        let (mut boxes, mut cells) = (0u64, 0u64);
        for c in chunks {
            for r in &c.roots.boxes {
                boxes += u64::from(r.depth.min(r.site.y + 1)) * u64::from(2 * r.radius + 1) * u64::from(2 * r.radius + 1);
                cells += r.cells.len() as u64;
            }
        }
        let wants: usize = chunks.iter().map(|c| c.wants().count()).sum();
        let shared_wants: usize = shared.iter().map(Vec::len).sum();
        let shared_voxels: usize = shared.iter().map(|b| b.iter().filter(|e| e.ahead == 0.0 && e.stands > 0.0).count()).sum();
        use cubarium_voxel::profile::spot::count;
        count("n.root.drinks", 1);
        count("n.root.stands", n as u64);
        count("n.root.box_voxels", boxes);
        count("n.root.soil_cells", cells);
        count("n.root.wants", wants as u64);
        count("n.root.shared_wants", shared_wants as u64);
        count("n.root.shared_voxels", shared_voxels as u64);
    }
}

/// The drink after [`drink_reads`]: withdrawn from the live world at once (the chained
/// tick) or held as the plan (the overlapped tick), and what each voxel gave split among
/// its demanders proportional to demand. Returns active stands' [`Drink`]s in stand order.
fn drink_settle(
    flora: &mut Flora,
    target: &mut Target<'_>,
    threads: usize,
    scratch: &mut DrinkScratch,
) -> Vec<Drink> {
    cubarium_voxel::voxel_seq!(sp, "settle.withdraw");
    if let Target::Now(world) = target {
        let DrinkScratch { cell, batch, gave, .. } = &mut *scratch;
        batch.clear();
        for &(voxel, totals) in cell.0.iter().flatten() {
            if totals[1] > 0.0 {
                batch.push((voxel, totals[1]));
            }
        }
        world.withdraw_pores(batch, gave);
        // Summed, then booked once: the world's own arithmetic (`withdraw_pores`), so the
        // two ledgers agree to the bit.
        let mut total = 0.0;
        for (&(voxel, _), &got) in batch.iter().zip(gave.iter()) {
            total += got;
            cell[voxel][1] = got;
        }
        flora.ledger.transpired_m3 += total;
    }
    cubarium_voxel::voxel_seq_next!(sp, "settle.split");
    let planned = matches!(target, Target::Planned(_));
    let split = drink_split(flora, threads, scratch, planned);
    cubarium_voxel::voxel_seq_next!(sp, "settle.book");
    drink_book(flora, split, scratch, planned)
}

/// **The drink's split, computed** (PLANT-FINISH): each stand's share of what its cells
/// gave, each vine want's share, the ground-cover field's, and under a plan who each index
/// names. A read of the layer (`stands`, the vines' ids) and of the scratch only, so the
/// overlapped tick computes it beside the animals' reads ([`PlantStep::plan_ahead`]);
/// [`drink_book`] books it. Nothing the book writes (the vines' drink, the field's water) is
/// read here.
pub(crate) struct DrinkSplit {
    /// One [`Drink`] per active stand in stand order.
    out: Vec<Drink>,
    /// Each of the vines' wants' share, in the wants' order.
    vine_shares: Vec<f64>,
}

fn drink_split(flora: &Flora, threads: usize, scratch: &mut DrinkScratch, planned: bool) -> DrinkSplit {
    let DrinkScratch {
        cell,
        chunks,
        used,
        vine_wants,
        vine_ids,
        field_wants,
        field_ids,
        field_got,
        shared,
        ..
    } = scratch;
    cubarium_voxel::voxel_seq!(sp, "settle.stands");
    let read: usize = chunks.iter().take(*used).map(|c| c.ids.len()).sum();
    {
        // The same split as the read, so each chunk's `out` is its own stands' and its
        // range's start is its stands' place in the drink ([`Shared::pos`]).
        let (cell, shared) = (&*cell, &*shared);
        let follows = flora.config.income_follows_drink;
        for_chunks(read, threads, chunks, DrinkChunk::default, |range, chunk| {
            let DrinkChunk { out, bands, paid, .. } = chunk;
            paid.clear();
            paid.resize(out.len(), [0.0; 2]);
            for &(v, k, want) in bands.iter().flatten() {
                let [total, got] = cell[v as usize];
                let (take, pay) = stand_take(got, want, total, shared_at(shared, v, range.start as u32 + k));
                out[k as usize].taken_m3 += take;
                let p = &mut paid[k as usize];
                p[0] += want;
                p[1] += pay;
            }
            // Income follows the drink: `μ` times the share of its ask a stand got. A stand
            // every voxel paid in full keeps the soil's `μ` to the bit.
            if follows {
                for (d, &[asked, got]) in out.iter_mut().zip(paid.iter()) {
                    if asked > 0.0 && got < asked {
                        d.moisture *= (got / asked).max(0.0);
                    }
                }
            }
        });
    }
    cubarium_voxel::voxel_seq_next!(sp, "settle.vines");
    let vine_shares: Vec<f64> = if serial_reference() {
        vine_wants
            .iter()
            .map(|&(v, _, want)| {
                let [total, got] = cell[v as usize];
                split_proportional(got, want, total)
            })
            .collect()
    } else {
        // PLANT-THREADS: each want's share is a read of its cell's totals (a search of the
        // cell's band), found by chunks of the wants; the vines are credited in the wants'
        // order by the book, every vine's sum the one loop's.
        let (cell, wants) = (&*cell, &*vine_wants);
        for_chunks_floor(wants.len(), threads, WANT_CHUNK, &mut Vec::new(), || (), |range, _| {
            cubarium_voxel::voxel_spot!("settle.vines.workers", {
                wants[range]
                    .iter()
                    .map(|&(v, _, want)| {
                        let [total, got] = cell[v as usize];
                        split_proportional(got, want, total)
                    })
                    .collect::<Vec<f64>>()
            })
        })
        .into_iter()
        .flatten()
        .collect()
    };
    field_got.clear();
    field_got.resize(field_ids.len(), 0.0);
    cubarium_voxel::voxel_spot!("gc.split", {
        // GC-PERF: each want's share read by chunks of the wants, as the vines' are; the
        // stocks summed in the wants' order, every stock's sum the one loop's.
        let (cell, wants) = (&*cell, &*field_wants);
        let shares: Vec<Vec<f64>> = for_chunks_floor(wants.len(), threads, WANT_CHUNK, &mut Vec::new(), || (), |range, _| {
            wants[range]
                .iter()
                .map(|&(v, _, want)| {
                    let [total, got] = cell[v as usize];
                    split_proportional(got, want, total)
                })
                .collect::<Vec<f64>>()
        });
        for (&(_, k, _), share) in wants.iter().zip(shares.into_iter().flatten()) {
            field_got[k as usize] += share;
        }
    });
    cubarium_voxel::voxel_seq_next!(sp, "settle.out");
    // The chunks are consecutive runs of the active list. Keep their global
    // stand indices in scratch for the planned withdrawal's identity check.
    let mut out = Vec::with_capacity(read);
    for chunk in chunks.iter().take(*used) {
        debug_assert_eq!(chunk.ids.len(), chunk.out.len());
        out.extend_from_slice(&chunk.out);
    }
    cubarium_voxel::voxel_seq_next!(sp, "settle.hold");
    // Under a plan, who it was made for, until the settle. The book changes no stand and no
    // vine's id.
    if planned {
        for chunk in chunks.iter_mut().take(*used) {
            chunk.idents.clear();
            chunk.idents.extend(chunk.ids.iter().map(|&i| (flora.stands[i as usize].site, flora.stands[i as usize].id)));
        }
        vine_ids.clear();
        vine_ids.extend(crate::cover::vine_ids(flora));
    }
    DrinkSplit { out, vine_shares }
}

/// **The drink's split, booked**: each vine credited its wants' shares in the wants' order,
/// the vines' drink and the field's water set, and the scratch left for the next call (the
/// chained tick) or the plan held for the settle (the overlapped tick). Each active stand's
/// [`Drink`].
fn drink_book(flora: &mut Flora, split: DrinkSplit, scratch: &mut DrinkScratch, planned: bool) -> Vec<Drink> {
    let DrinkSplit { out, vine_shares } = split;
    debug_assert_eq!(vine_shares.len(), scratch.vine_wants.len(), "a share per want");
    let seep_from = scratch.vine_seep_from;
    for (k, (&(_, vine, _), share)) in scratch.vine_wants.iter().zip(vine_shares).enumerate() {
        crate::cover::drink_credit(flora, vine as usize, share, k >= seep_from);
    }
    crate::cover::drink_done(flora);
    cubarium_voxel::voxel_spot!("gc.credit", { crate::groundcover::credit(&mut flora.field, &scratch.field_ids, &scratch.field_slots, &scratch.field_got) });
    if planned {
        scratch.pending = true;
    } else {
        // Leave the scratch all zero for the next call.
        clear_cells(&mut scratch.cell);
    }
    out
}

/// The whole drink in one call, as the step's parts run it: the vines' wants, the reads
/// and the settle. The unit tests' handle on the phase.
#[cfg(test)]
fn drink(flora: &mut Flora, target: &mut Target<'_>, threads: usize, dt: f64) -> Vec<Drink> {
    let mut scratch = std::mem::take(&mut flora.drink.0);
    {
        let view = target.world().view();
        let DrinkScratch {
            vine_box,
            vine_drinkable,
            vine_wants,
            vine_seep_from,
            ..
        } = &mut scratch;
        *vine_seep_from = crate::cover::drink_wants(flora, &view, vine_box, vine_drinkable, vine_wants, BodyTime::Fixed(dt), threads);
    }
    let (stand_areas, field_areas) = flora.transpiring_ground_m2(target.world().config());
    {
        let view = target.world().view();
        let DrinkScratch { field_wants, field_ids, field_slots, .. } = &mut scratch;
        let Flora { config, field, .. } = &mut *flora;
        let mine = field.members(&Active::all());
        crate::groundcover::drink_wants(config, field, &mine, &field_areas, &view, field_wants, field_ids, field_slots, dt, threads);
    }
    let sky = std::mem::take(&mut flora.sky);
    drink_reads(flora, &stand_areas, &sky, target.world(), threads, &mut scratch, BodyTime::Fixed(dt), &Active::all());
    flora.sky = sky;
    let out = drink_settle(flora, target, threads, &mut scratch);
    flora.drink.0 = scratch;
    out
}

/// Release the keys while retaining sparse capacity for the next tick.
fn clear_cells(cell: &mut DrinkCells) {
    for band in &mut cell.0 {
        band.clear();
    }
}

/// [`crate::Flora::settle_drink`]: apply a planned drink to the live world, all three steps
/// on the calling thread.
pub(crate) fn settle_drink(flora: &mut Flora, world: &mut World) {
    if let Some(mut plan) = take_plan(flora) {
        plan.withdraw(world);
        finish(flora, plan);
    }
}

/// The planned drink, out of the layer; `None` when nothing is planned.
pub(crate) fn take_plan(flora: &mut Flora) -> Option<DrinkPlan> {
    if !flora.drink.0.pending {
        return None;
    }
    Some(DrinkPlan(std::mem::take(&mut flora.drink.0)))
}

/// A drink [`crate::Flora::step_planned`] planned against a read copy, out of the layer
/// ([`crate::Flora::take_drink_plan`]) so the live world can take it
/// ([`DrinkPlan::withdraw`]) while the rest of the plant and animal leg still runs, and
/// then handed back ([`crate::Flora::finish_drink`]) to book it. Holds the drink's scratch,
/// which goes back to the layer with it.
pub struct DrinkPlan(DrinkScratch);

impl std::fmt::Debug for DrinkPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DrinkPlan")
    }
}

impl DrinkPlan {
    /// The world's half: one batched withdrawal, with entries in ascending voxel order —
    /// the order the chained tick withdraws in — each bounded by the cell's drinkable
    /// share **now**, drawn from its shared soil bucket or the saturated row's aquifer.
    /// Books the world's `transpiration_out` (and, under a closed budget, the atmosphere)
    /// once for the batch, and keeps every receipt for
    /// [`crate::Flora::finish_drink`]. Touches no plant.
    pub fn withdraw(&mut self, world: &mut World) {
        self.withdraw_with(world, 1);
    }

    /// Tests: the last withdrawal's batch length and how many of its cells came up short.
    #[cfg(test)]
    pub(crate) fn withdrawn_counts(&self) -> (usize, usize) {
        (self.0.batch.len(), self.0.short.len())
    }

    /// [`DrinkPlan::withdraw`] over `threads` (PAR-START): the bounds read band by band on
    /// the compute pool, the withdrawal split by soil column on the water pool
    /// ([`World::withdraw_pores_with`]); the same batch, receipts and books to the bit.
    pub fn withdraw_with(&mut self, world: &mut World, threads: usize) {
        let threads = if serial_reference() { 1 } else { threads };
        let below = chunk_floor(WITHDRAW_SERIAL_BELOW);
        let DrinkScratch {
            cell,
            receipts,
            short,
            batch,
            bounded,
            gave,
            ..
        } = &mut self.0;
        receipts.clear();
        short.clear();
        // Every planned voxel's bound against the live world now, then one batched
        // withdrawal in ascending voxel order.
        {
            let view = world.view();
            withdraw_batch(cell, &view, batch, bounded, threads);
        }
        world.withdraw_pores_below(batch, gave, threads, below);
        receipts.extend_from_slice(gave);
        // Short only where the water left less than the plan: a receipt a rounding
        // below its request is the chained tick's receipt too.
        for &k in bounded.iter() {
            short.push((batch[k as usize].0 as u32, gave[k as usize]));
        }
    }
}

/// Planned drink cells under which [`DrinkPlan::withdraw_with`] withdraws on the calling
/// thread, and the fewest a worker reads the bounds of (layout numbers, not knobs: below
/// them the pool's hand-off costs more than the cells).
pub(crate) const WITHDRAW_SERIAL_BELOW: usize = 2048;
const WITHDRAW_CHUNK: usize = 1024;

/// The withdrawal's batch: every planned voxel's `(voxel, volume)` in ascending voxel
/// order, its volume the plan bounded by the cell's drinkable water now; and the batch
/// positions whose bound fell below the plan (`volume < planned`), ascending. The bands'
/// cells, end to end, are read in contiguous runs on the compute pool ([`for_chunks_floor`])
/// and the runs joined in order: the same batch at any thread count.
fn withdraw_batch(cell: &DrinkCells, view: &VoxelView<'_>, batch: &mut Vec<(usize, f64)>, bounded: &mut Vec<u32>, threads: usize) {
    batch.clear();
    bounded.clear();
    // Where each band's cells start, end to end.
    let mut starts = Vec::with_capacity(cell.0.len() + 1);
    let mut n = 0;
    for band in &cell.0 {
        starts.push(n);
        n += band.len();
    }
    starts.push(n);
    let read = |range: std::ops::Range<usize>, batch: &mut Vec<(usize, f64)>, bounded: &mut Vec<u32>| {
        let mut b = starts.partition_point(|&s| s <= range.start) - 1;
        let mut at = range.start;
        while at < range.end {
            let band = &cell.0[b];
            let (from, to) = (at - starts[b], (range.end - starts[b]).min(band.len()));
            for &(voxel, totals) in &band[from..to] {
                let planned = totals[1];
                if planned > 0.0 {
                    let volume = planned.min(drinkable_m3(view, voxel)).max(0.0);
                    if volume < planned {
                        bounded.push(batch.len() as u32);
                    }
                    batch.push((voxel, volume));
                }
            }
            at = starts[b] + to;
            b += 1;
        }
    };
    if chunk_count_floor(n, threads, WITHDRAW_CHUNK) <= 1 {
        read(0..n, batch, bounded);
        return;
    }
    let mut states: Vec<()> = Vec::new();
    let parts = for_chunks_floor(n, threads, WITHDRAW_CHUNK, &mut states, || (), |range, _| {
        let (mut b, mut s) = (Vec::new(), Vec::new());
        read(range, &mut b, &mut s);
        (b, s)
    });
    for (b, s) in parts {
        let base = batch.len() as u32;
        bounded.extend(s.into_iter().map(|k| base + k));
        batch.extend_from_slice(&b);
    }
}

/// [`crate::Flora::finish_drink`]: book what the world gave and debit the shortfalls.
pub(crate) fn finish(flora: &mut Flora, plan: DrinkPlan) {
    let mut scratch = plan.0;
    let DrinkScratch {
        cell,
        chunks,
        used,
        vine_wants,
        vine_seep_from,
        pending,
        vine_ids,
        short,
        receipts,
        field_wants,
        field_ids,
        shared,
        ..
    } = &mut scratch;
    *pending = false;
    // The receipts in the world's own order, summed and then booked once as the world
    // books them (`withdraw_pores`), so the two ledgers agree to the bit.
    let mut total = 0.0;
    for &got in receipts.iter() {
        total += got;
    }
    flora.ledger.transpired_m3 += total;
    receipts.clear();
    // A shortfall comes off whoever asked, by the same split that credited them.
    if !short.is_empty() {
        let debit = |v: u32, want: f64| -> Option<f64> {
            let k = short.binary_search_by_key(&v, |p| p.0).ok()?;
            let [total, planned] = cell[v as usize];
            let got = short[k].1;
            Some(split_proportional(planned, want, total) - split_proportional(got, want, total))
        };
        // A stand's shortfall by the split that credited it ([`stand_take`]): in a voxel
        // stands share, off the smallest first.
        let stand_debit = |v: u32, pos: u32, want: f64| -> Option<f64> {
            let k = short.binary_search_by_key(&v, |p| p.0).ok()?;
            let [total, planned] = cell[v as usize];
            let got = short[k].1;
            let s = shared_at(shared, v, pos);
            Some(stand_take(planned, want, total, s).0 - stand_take(got, want, total, s).0)
        };
        let mut start = 0u32;
        for chunk in chunks.iter().take(*used) {
            let base = start;
            start += chunk.ids.len() as u32;
            for &(v, k, want) in chunk.wants() {
                let Some(d) = stand_debit(v, base + k, want) else { continue };
                let (site, id) = chunk.idents[k as usize];
                // The stand by id among the site's (a plant and a fungus may share it).
                if let Some(j) = crate::on_site(&flora.stands, site).find(|&j| flora.stands[j].id == id) {
                    let s = &mut flora.stands[j];
                    s.water_m3 = (s.water_m3 - d).max(0.0);
                }
            }
        }
        for (k, &(v, vine, want)) in vine_wants.iter().enumerate() {
            let Some(d) = debit(v, want) else { continue };
            let seep = k >= *vine_seep_from;
            crate::cover::drink_debit(flora, vine_ids[vine as usize], d, seep);
        }
        for &(v, k, want) in field_wants.iter() {
            let Some(d) = debit(v, want) else { continue };
            let (site, species) = field_ids[k as usize];
            crate::groundcover::debit(&mut flora.field, site, species, d);
        }
        short.clear();
    }
    clear_cells(cell);
    flora.drink.0 = scratch;
}

/// One demander's share of what the core accepted. A zero total means a zero share:
/// never `0/0`.
pub(crate) fn split_proportional(accepted: f64, want: f64, total: f64) -> f64 {
    if total <= 0.0 || want <= 0.0 || accepted <= 0.0 {
        return 0.0;
    }
    if want >= total {
        return accepted;
    }
    accepted * want / total
}

/// The soil voxels of a site's root box, as flat voxel indices: `|dx| <=
/// rooting_radius`, `|dz| <= rooting_radius`, `support.y - rooting_depth < y <=
/// support.y`, `x` wrapped and `z` clipped at the walls. Membership is per voxel, not
/// contiguous: a soil pocket under a stratum is in the box if it is in the box.
fn root_box(view: &VoxelView<'_>, site: Site, sc: &SpeciesConfig) -> Vec<usize> {
    let mut out = Vec::new();
    root_box_into(view, site, sc, &mut out);
    out
}

/// [`root_box`] into a buffer the caller reuses, which is cleared first.
fn root_box_into(view: &VoxelView<'_>, site: Site, sc: &SpeciesConfig, out: &mut Vec<usize>) {
    root_box_dims_into(view, site, sc.rooting_depth, sc.rooting_radius, out);
}

/// [`root_box_into`] for a box given by its own depth and radius.
fn root_box_dims_into(
    view: &VoxelView<'_>,
    site: Site,
    rooting_depth: u32,
    rooting_radius: u32,
    out: &mut Vec<usize>,
) {
    out.clear();
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::add(
        cubarium_voxel::profile::Count::BoxVoxels,
        u64::from(rooting_depth.min(site.y + 1))
            * u64::from(2 * rooting_radius + 1)
            * u64::from(2 * rooting_radius + 1),
    );
    let c = view.config;
    let span = rooting_depth.min(site.y + 1);
    if span == 0 {
        return;
    }
    let y_lo = site.y + 1 - span;
    // `c.index`'s own arithmetic with the `x` wrap taken once per box rather than once per
    // voxel: row `(y, z)` starts at `(y · depth + z) · width`, and `x` steps from the box's
    // wrapped west edge, wrapping at the seam. Same voxels, same order.
    let width = c.width as usize;
    let xs = c.wrap().x_span(site.x, rooting_radius);
    // The span's own columns, the whole ring once when the box is wider than the ring.
    let x_west = xs.start as usize;
    let row_len = xs.len as usize;
    for z in c.wrap().z_span(site.z, rooting_radius).iter() {
        for y in y_lo..=site.y {
            let row = (y as usize * c.depth as usize + z as usize) * width;
            let mut x = x_west;
            for _ in 0..row_len {
                let i = row + x;
                if view.material[i] == Material::Soil {
                    out.push(i);
                }
                x += 1;
                if x == width {
                    x = 0;
                }
            }
        }
    }
}

/// What one cell of ground offers a root, on the scale `μ` and the establishment water
/// gate read:
/// `a = (p − wp)/(fc − wp)` with `p` the cell's pore fraction and `wp`, `fc` its **own**
/// material's wilting point and field capacity, floored at zero.
///
/// `a` is 0 at the wilting point, 1 at field capacity — what drained ground holds — and
/// `(1 − wp)/(fc − wp)` at saturation. A material with no band between the two (air,
/// bedrock) offers nothing. `materials` is the world's own (`config.materials`).
pub fn available_water(materials: &Materials, material: Material, pore: f64) -> f64 {
    let (wp, fc) = (
        materials.wilting_point(material),
        materials.field_capacity(material),
    );
    if fc <= wp {
        return 0.0;
    }
    ((pore - wp) / (fc - wp)).max(0.0)
}

/// Cubic metres of cell `i`'s pore water above its wilting point: what a root may drink.
fn drinkable_m3(view: &VoxelView<'_>, i: usize) -> f64 {
    let (m, mats) = (view.material[i], &view.config.materials);
    (view.pore(i) - mats.wilting_point(m)).max(0.0)
        * mats.pore_capacity(m)
        * view.config.voxel_volume()
}

/// The mean [`available_water`] of a root box, `None` for a box with no plant-available
/// band in it at all. Each cell is weighted by the volume of its band,
/// `(fc − wp) · pore_capacity`, so the mean is the drinkable water the box holds over what
/// it would hold at field capacity: a box that mixes materials reads as the water it can
/// actually offer.
fn mean_available(view: &VoxelView<'_>, box_: &[usize]) -> Option<f64> {
    let mut water = 0.0;
    let mut band = 0.0;
    let mats = &view.config.materials;
    for &i in box_ {
        let m = view.material[i];
        let w = (mats.field_capacity(m) - mats.wilting_point(m)).max(0.0) * mats.pore_capacity(m);
        water += available_water(mats, m, view.pore(i)) * w;
        band += w;
    }
    if band <= 0.0 {
        None
    } else {
        Some(water / band)
    }
}

/// The fraction of a root box's voxels at or above the species' `saturated_pore`: how
/// much of the root zone has no air left in it. Counted per voxel, not weighted by
/// capacity, because what a root needs is somewhere to breathe and not a volume of it.
///
/// A box with no voxels at all is **not** waterlogged: there is no soil there to hold
/// water, and that stand's problem is `μ`, which already reads an empty box as wilting.
fn saturated_fraction(view: &VoxelView<'_>, box_: &[usize], sc: &SpeciesConfig) -> f64 {
    if box_.is_empty() {
        return 0.0;
    }
    let n = box_
        .iter()
        .filter(|&&i| view.pore(i) >= sc.saturated_pore)
        .count();
    n as f64 / box_.len() as f64
}

/// The aeration stress a root box at saturated fraction `f` asks for: zero at and below
/// the species' `establish_saturated_max`, one at a wholly saturated box, linear between.
///
/// The tolerance is `establish_saturated_max` and not a knob of its own, because a site a
/// species may germinate on is a site it does not stress on. A species whose ceiling is at
/// or above 1 — umbrellafrond's placeholder is exactly 1.0 — asks for no saturation stress
/// anywhere, and its drowning path is `drown_depth_m` alone.
///
/// This is a **target**, not an increment: the stress relaxes toward it first-order, so a
/// box held half saturated settles at a stress strictly inside `0..1` and the two rates
/// say how fast it gets there rather than which boundary it ramps to.
fn aeration_target(saturated: f64, sc: &SpeciesConfig) -> f64 {
    let tol = sc.establish_saturated_max;
    if tol >= 1.0 {
        return 0.0;
    }
    ((saturated - tol) / (1.0 - tol)).clamp(0.0, 1.0)
}

/// `μ`: the species' ramp ([`SpeciesConfig::moisture_at`]) over the root box's mean
/// available water, between `wilt_water` and `full_water`. An empty box is a wilting one.
/// [`drink`] reads the same thing in one pass with the rest of its box ([`read_root_box`]);
/// this is the reference its test holds it to.
#[cfg(test)]
fn moisture_of(view: &VoxelView<'_>, box_: &[usize], sc: &SpeciesConfig) -> f64 {
    match mean_available(view, box_) {
        None => 0.0,
        Some(mean) => sc.moisture_at(mean),
    }
}

/// Zero at or below `lo`, one at or above `hi`, linear between. A `hi` at or below `lo`
/// is a step at `hi`.
pub(crate) fn ramp(value: f64, lo: f64, hi: f64) -> f64 {
    if hi <= lo {
        return if value >= hi { 1.0 } else { 0.0 };
    }
    ((value - lo) / (hi - lo)).clamp(0.0, 1.0)
}

// --------------------------------------------------------------- 5b. substrate

/// A mycelium box's extent ([`mycelium_sites_into`]'s): its rows `y_lo..=y_hi` and its
/// half-width `r`, and whether a column can repeat (a box wider than the ring).
#[derive(Clone, Copy)]
struct MyceliumBox {
    site: Site,
    r: i64,
    y_lo: u32,
    y_hi: u32,
    width: i64,
    wrap: cubarium_voxel::Wrap,
}

impl MyceliumBox {
    fn of(view: &VoxelView<'_>, site: Site, sc: &SpeciesConfig) -> MyceliumBox {
        let c = view.config;
        let up_down = i64::from(sc.substrate_reach_up_down);
        MyceliumBox {
            site,
            r: sc.rooting_radius as i64,
            y_lo: (i64::from(site.y) - up_down).max(0) as u32,
            y_hi: (i64::from(site.y) + up_down).min(i64::from(c.height.max(1) - 1)) as u32,
            width: c.width.max(1) as i64,
            wrap: c.wrap(),
        }
    }

    /// Whether a column can be met twice: then the walks below do not hold, and the site
    /// list does.
    fn may_repeat(&self) -> bool {
        2 * self.r + 1 > self.width || (self.wrap.wrap_z && 2 * self.r + 1 > i64::from(self.wrap.depth))
    }

    /// The position of `(dx, y, dz)` in [`mycelium_sites_into`]'s order (`dz`, then `y`,
    /// then `dx`).
    fn order(&self, dx: i64, y: u32, dz: i64) -> u64 {
        let side = (2 * self.r + 1) as u64;
        let rows = u64::from(self.y_hi - self.y_lo + 1);
        (((dz + self.r) as u64 * rows) + u64::from(y - self.y_lo)) * side + (dx + self.r) as u64
    }

    /// Every ground entry in the box, `(order, ground index)` sorted in the site list's
    /// order. Returns the number of candidates scanned, excluding search probes.
    /// Not for a box that [`MyceliumBox::may_repeat`].
    fn ground_sorted(&self, ground: &[Ground], out: &mut Vec<(u64, usize)>) -> usize {
        out.clear();
        let mut scanned = 0;
        let z = i64::from(self.site.z);
        let Some(span) = self.wrap.z_interval(z - self.r, z + self.r) else { return 0 };
        // Ground is sorted by (x, y, z). Seek to the near edge of each row and
        // skip the rest of it after the far edge. A seam gives two such intervals.
        for zs in span.runs() {
            if zs.is_empty() {
                continue;
            }
            for dx in -self.r..=self.r {
                let x = (i64::from(self.site.x) + dx).rem_euclid(self.width) as u32;
                let first = Site { x, y: self.y_lo, z: zs.start };
                let mut gi = ground.partition_point(|g| g.site < first);
                while let Some(g) = ground.get(gi) {
                    let Site { x: gx, y, z: gz } = g.site;
                    if gx != x || y > self.y_hi {
                        break;
                    }
                    scanned += 1;
                    if gz < zs.start {
                        gi = gallop(ground, gi, Site { x, y, z: zs.start });
                    } else if gz >= zs.end {
                        if y == self.y_hi {
                            break;
                        }
                        gi = gallop(ground, gi, Site { x, y: y + 1, z: zs.start });
                    } else {
                        let dz = self.wrap.dz(z, i64::from(gz));
                        out.push((self.order(dx, y, dz), gi));
                        gi += 1;
                    }
                }
            }
        }
        out.sort_unstable_by_key(|e| e.0);
        scanned
    }

    /// The same entries through a [`GroundIndex`]: one short column per
    /// `(x, z)` of the box.
    fn ground_indexed(&self, index: &GroundIndex, out: &mut Vec<(u64, usize)>) {
        out.clear();
        for dz in -self.r..=self.r {
            let z = i64::from(self.site.z) + dz;
            let Some(z) = self.wrap.z(z) else { continue };
            for dx in -self.r..=self.r {
                let x = (i64::from(self.site.x) + dx).rem_euclid(self.width) as usize;
                for &(y, gi) in index.column(x, z as usize) {
                    if y >= self.y_lo && y <= self.y_hi {
                        out.push((self.order(dx, y, dz), gi as usize));
                    }
                }
            }
        }
        out.sort_unstable_by_key(|e| e.0);
    }
}

/// The **mycelium box** of a saprotroph on `site`: `|dx| <= rooting_radius`, `|dz| <=
/// rooting_radius`, `|dy| <= `[`SpeciesConfig::substrate_reach_up_down`], `x` wrapped and
/// `z` wrapped on a torus (clipped on a ring), `y` clipped, read as support **sites** rather than as soil voxels,
/// in a fixed geometric order, deduplicated.
///
/// Sites, not voxels, because what a fungus eats is a *stock on the ground* and the ground
/// stocks live one per support face. A site in the box that has never held anything has no
/// [`Ground`] and therefore no dead wood, which is the same thing as holding none.
///
/// **The vertical reach is its own field and symmetric**, unlike [`root_box`], which
/// reaches `rooting_depth` **down** and never up: mycelium in a log is not a root in soil,
/// so a spore one voxel above or below a log still finds it. `substrate_reach_up_down`
/// decides it and the soil-water box is separate.
///
/// Still a box and not a path: a log across a one-voxel wall is in reach of a mycelium that
/// could not actually grow through it, exactly as [`crate::Reach`] is a box with no line of
/// sight in it.
fn mycelium_sites(view: &VoxelView<'_>, site: Site, sc: &SpeciesConfig) -> Vec<Site> {
    let mut out = Vec::new();
    mycelium_sites_into(view, site, sc, &mut out);
    out
}

/// [`mycelium_sites`] into a buffer the caller keeps: the same sites in the same order.
fn mycelium_sites_into(view: &VoxelView<'_>, site: Site, sc: &SpeciesConfig, out: &mut Vec<Site>) {
    out.clear();
    let c = view.config;
    let up_down = i64::from(sc.substrate_reach_up_down);
    let y_lo = (i64::from(site.y) - up_down).max(0) as u32;
    let y_hi = (i64::from(site.y) + up_down).min(i64::from(c.height.max(1) - 1)) as u32;
    let r = sc.rooting_radius as i64;
    let width = c.width.max(1) as i64;
    // Only a box wider than the world can meet a column twice (the `x` wrap); otherwise
    // every site generated is new and the dedup scan is skipped.
    let may_repeat = 2 * r + 1 > width || (c.wrap().wrap_z && 2 * r + 1 > i64::from(c.depth));
    for dz in -r..=r {
        let z = site.z as i64 + dz;
        let Some(z) = c.wrap().z(z) else { continue };
        for y in y_lo..=y_hi {
            for dx in -r..=r {
                let x = (site.x as i64 + dx).rem_euclid(width) as u32;
                let s = Site { x, y, z: z as u32 };
                if !may_repeat || !out.contains(&s) {
                    out.push(s);
                }
            }
        }
    }
}

/// The **substrate** a saprotroph's mycelium box holds — dead wood **and litter**, as the
/// two numbers it is the sum of — which is what `establish_substrate_min` is compared
/// against and what step 5b draws on. **`(0.0, 0.0)` for a [`Trophic::Photo`] species**,
/// whose substrate gate is open whatever the ground holds — the box walk is skipped
/// entirely for the five plants.
///
/// Both pools, because dead organic matter is dead organic matter to a fungus: a log and
/// the leaf litter around it are the same food, differing in how fast they decompose on
/// their own, and a decomposer that could only eat trunks starved on a floor deep in
/// shed foliage. Carrion is **not** in the sum: a corpse is a consumer's own pool and
/// out of this round's scope.
pub(crate) fn substrate_pools_in_box(
    view: &VoxelView<'_>,
    ground: &[Ground],
    site: Site,
    sc: &SpeciesConfig,
) -> (f64, f64) {
    if sc.trophic != Trophic::Saprotroph {
        return (0.0, 0.0);
    }
    let mut dead_wood = 0.0;
    let mut litter = 0.0;
    let b = MyceliumBox::of(view, site, sc);
    if b.may_repeat() {
        for gi in mycelium_sites(view, site, sc)
            .into_iter()
            .filter_map(|s| ground.binary_search_by_key(&s, |g| g.site).ok())
        {
            dead_wood += ground[gi].dead_wood;
            litter += ground[gi].litter;
        }
        return (dead_wood, litter);
    }
    // The same entries summed in the same order as the site list's, found by column.
    let mut found = Vec::new();
    b.ground_sorted(ground, &mut found);
    for &(_, gi) in &found {
        dead_wood += ground[gi].dead_wood;
        litter += ground[gi].litter;
    }
    (dead_wood, litter)
}

/// [`substrate_pools_in_box`] summed: the one number the gate and the income rule read.
pub(crate) fn substrate_in_box(
    view: &VoxelView<'_>,
    ground: &[Ground],
    site: Site,
    sc: &SpeciesConfig,
) -> f64 {
    let (dead_wood, litter) = substrate_pools_in_box(view, ground, site, sc);
    dead_wood + litter
}

/// Step 5b: what every saprotroph took out of the **dead wood and the litter** this tick,
/// in `stands` order, zero for every [`Trophic::Photo`] stand.
///
/// **[`drink`]'s rule, on both dead pools.** Each saprotroph asks for
/// `substrate_uptake_per_s · W · μ · dt`, split across the pools of its own mycelium box
/// pro rata by what each holds; then every pool is drawn on **once** for the total asked of
/// it, through the same [`crate::take_pool`] a consumer's `take_dead_wood` and
/// `take_litter` use, and what it gave up is shared among its demanders proportional to
/// demand. Collect-then-withdraw is the model's rule for a shared bounded stock, and it is
/// the reason two fungi on one log share it instead of the earlier site in the sweep
/// eating its fill first.
///
/// **A site holds two pools, and each is a pool in that split.** The dead wood and the
/// litter of one ground entry are two separate stocks in the pro-rata draw, exactly as
/// two sites' logs are: there is no preference between them, so a box holding twice as
/// much litter as wood gives up twice as much litter, and neither is drawn on before the
/// other. The withdrawal order is `(site, pool)`, with dead wood before litter at a site,
/// which no result depends on because every pool is drawn on once for its whole share.
///
/// **The yield is applied per pool, not to the sum** ([`yield_of`]). The two pools carry
/// their own mineral and their own energy per unit — litter's retained energy is capped
/// by `e_d_max` and a log's is not — and `take_pool` hands each over at its own density,
/// so what became tissue is computed from each withdrawal separately and summed. A
/// high-energy log therefore cannot pay for tissue built out of low-energy litter; the
/// [`Substrate::gross`] this returns is that sum, and [`grow`] spends it.
///
/// The uptake is bounded twice — by the rate and by the pools — so an empty log feeds
/// nothing and a pool can never go negative. It is **not** multiplied by
/// `1 − aeration_stress`: a saprotroph's only water term is `μ`. So a spore will not
/// start on a waterlogged log, while the mycelium already in one pays nothing.
///
/// Nothing is booked at the layer's boundary here. The material moves from a ground stock
/// to a stand, both inside this layer, so the only ledger term it touches is the
/// per-species diagnostic [`FloraLedger::substrate_uptake`]; the organic matter the fungus
/// does **not** keep is respired in [`grow`], where every other respiration is.
fn feed(flora: &mut Flora, world: &World, drink: &[Drink], threads: usize, time: BodyTime, act: &Active) -> Vec<Substrate> {
    let plan = feed_plan(flora, world, drink, threads, time, act);
    feed_apply(flora, plan)
}

/// **Feed's wants, computed** (PLANT-FINISH): which stands the step feeds, what each fungus
/// asks of each pool of its box (filed in the withdrawal order) and what its box held. A
/// read of the stands' kind, site, wood, foliage and reserve, of the ground's dead wood and
/// litter, of the drink and of the world, so the overlapped tick computes it beside the
/// animals' reads ([`PlantStep::plan_ahead`]). What runs between there and [`feed_apply`]
/// writes none of them: the drink's book (the vines' drink, the field's water), the colony
/// boundary and the animals' reads (they read the layer), and the defences' decay (each
/// stand's `defence`).
pub(crate) struct FeedPlan {
    out: Vec<Substrate>,
    mine: Vec<u32>,
    wants: Vec<Want>,
    /// What it read: the stand list's and the ground list's lengths, checked at the apply.
    lens: (usize, usize),
}

fn feed_plan(flora: &Flora, world: &World, drink: &[Drink], threads: usize, time: BodyTime, act: &Active) -> FeedPlan {
    cubarium_voxel::voxel_seq!(fsp, "feed.index");
    // A spread step (PLANT-SPREAD) feeds its own slice's fungi.
    let mine = crate::spread::mine(act, &flora.spread_edits, &flora.stands);
    debug_assert_eq!(drink.len(), mine.len());
    let mut out = vec![Substrate::default(); mine.len()];
    let upkeep = Climate::of(world, flora.config.upkeep_q10).upkeep;
    let view = world.view();
    // Only a whole step builds the column index. In a slice, each hungry
    // fungus can seek straight to its rows in the live, site-sorted ground.
    let index = act.is_all().then(|| {
        GroundIndex::build(&flora.ground, view.config.width, view.config.depth)
    });
    cubarium_voxel::voxel_seq_next!(fsp, "feed.wants");
    // Every fungus's wants, gathered per chunk of stands in stand order: what each asks of
    // each pool of its box. A read of the ground alone, so the chunks split cleanly.
    let parts: Vec<(Vec<Want>, Vec<(usize, f64)>)> = {
        let Flora {
            config,
            stands,
            ground,
            ..
        } = &*flora;
        let (index, view, mine) = (index.as_ref(), &view, &mine[..]);
        for_chunks(
            mine.len(),
            threads,
            &mut Vec::new(),
            || (),
            |range, _| {
                let mut wants: Vec<Want> = Vec::new();
                let mut helds: Vec<(usize, f64)> = Vec::new();
                let mut sites: Vec<Site> = Vec::new();
                let mut found: Vec<(u64, usize)> = Vec::new();
                let mut pools: Vec<(usize, Pool, f64)> = Vec::new();
                for m in range {
                    let stand = &stands[mine[m] as usize];
                    let sc = config.species(stand.species);
                    if sc.trophic != Trophic::Saprotroph {
                        continue;
                    }
                    let dt = time.dt(stand.last_step_tick);
                    let mu = drink[m].moisture;
                    let raw = (sc.substrate_uptake_per_s * stand.wood * mu * dt).max(0.0);
                    if !(raw > 0.0) {
                        continue;
                    }
                    pools.clear();
                    // The box's ground entries in the site list's order, found column by
                    // column (or through the site list, for a box wider than the ring).
                    let b = MyceliumBox::of(view, stand.site, sc);
                    found.clear();
                    if b.may_repeat() {
                        mycelium_sites_into(view, stand.site, sc, &mut sites);
                        found.extend(sites.iter().filter_map(|&s| match index {
                            Some(index) => index.get(s),
                            None => ground.binary_search_by_key(&s, |g| g.site).ok(),
                        }).map(|gi| (0, gi)));
                    } else if let Some(index) = index {
                        b.ground_indexed(index, &mut found);
                    } else {
                        b.ground_sorted(ground, &mut found);
                    }
                    for &(_, gi) in &found {
                        for pool in [Pool::DeadWood, Pool::Litter] {
                            let held = pool.held(&ground[gi]);
                            if held > 0.0 {
                                pools.push((gi, pool, held));
                            }
                        }
                    }
                    let total: f64 = pools.iter().map(|&(_, _, w)| w).sum();
                    if !(total > 0.0) {
                        continue;
                    }
                    helds.push((m, total));
                    // A satiated decomposer cannot remove its neighbours' litter simply
                    // to respire income it has nowhere to put. This is a demand rule,
                    // using the same upkeep, construction and reserve room as growth —
                    // the mycelium's room read at this box's food, the caps' at this `μ`.
                    let spend = substrate_spend(sc, stand, upkeep, total, mu, dt);
                    let want = if sc.substrate_budgeted {
                        // Income per unit of the pro-rata mix, at each pool's own
                        // energy and mineral density, rather than its nominal yield.
                        let gross: f64 = pools.iter().map(|&(gi, pool, _)| {
                            let g = &ground[gi];
                            let (organic, mineral, energy) = match pool {
                                Pool::DeadWood => (g.dead_wood, g.dead_wood_mineral, g.dead_wood_energy),
                                Pool::Litter => (g.litter, g.litter_mineral, g.litter_energy),
                            };
                            yield_of(sc, Taken { organic, mineral, energy })
                        }).sum();
                        if gross > 0.0 { raw.min(spend * total / gross) } else { 0.0 }
                    } else { raw };
                    for &(gi, pool, held) in &pools {
                        let share = split_proportional(want, held, total);
                        if share > 0.0 {
                            wants.push(Want {
                                gi,
                                pool,
                                rank: m,
                                want: share,
                            });
                        }
                    }
                }
                (wants, helds)
            },
        )
    };
    cubarium_voxel::voxel_seq_next!(fsp, "feed.take");
    let (parts, helds): (Vec<Vec<Want>>, Vec<Vec<(usize, f64)>>) = parts.into_iter().unzip();
    for &(m, held) in helds.iter().flatten() {
        out[m].held = held;
    }
    // Filed by `(site, pool)`: a stable counting sort of wants generated in ascending
    // stand order is the sort by `(ground index, pool, stand)` — no stand asks one pool
    // twice — so the withdrawal order is the ground's own site order, dead wood before
    // litter at a site, and nothing depends on how the stands were reached or split.
    let wants = file_by_pool(&parts, flora.ground.len());
    FeedPlan { out, mine, wants, lens: (flora.stands.len(), flora.ground.len()) }
}

/// [`feed`]'s withdrawals: each pool taken once for all who asked of it, in the ground's
/// order, and each share booked to who asked.
fn feed_apply(flora: &mut Flora, plan: FeedPlan) -> Vec<Substrate> {
    let FeedPlan { mut out, mine, wants, lens } = plan;
    assert_eq!(lens, (flora.stands.len(), flora.ground.len()), "feed's plan was made for these lists");
    let Flora {
        config,
        stands,
        ground,
        ledger,
        ..
    } = flora;

    // Reused across pools so a tick with many fungi allocates once.
    let mut shares: Vec<Taken> = Vec::new();
    let mut at = 0;
    while at < wants.len() {
        let (gi, pool) = (wants[at].gi, wants[at].pool);
        let mut end = at;
        let mut total = 0.0;
        while end < wants.len() && wants[end].gi == gi && wants[end].pool == pool {
            total += wants[end].want;
            end += 1;
        }
        // One bounded withdrawal for the whole pool, whatever asked for it.
        if let Some(taken) = pool.take(&mut ground[gi], total) {
            ledger.substrate_by_pool[match pool { Pool::DeadWood => 0, Pool::Litter => 1 }] += taken.organic;
            split_shares(taken, &wants[at..end], &mut shares);
            for (w, share) in wants[at..end].iter().zip(shares.iter().copied()) {
                let s = &mut out[w.rank];
                s.taken.organic += share.organic;
                s.taken.mineral += share.mineral;
                s.taken.energy += share.energy;
                // Per pool, at that pool's own mineral and energy density.
                let si = mine[w.rank] as usize;
                s.gross += yield_of(config.species(stands[si].species), share);
            }
        }
        at = end;
    }
    for (&si, substrate) in mine.iter().zip(&out) {
        ledger.substrate_uptake[stands[si as usize].species.index()] += substrate.taken.organic;
    }
    out
}

fn substrate_spend(sc: &SpeciesConfig, stand: &Stand, upkeep: f64, held: f64, mu: f64, dt: f64) -> f64 {
    let w = stand.wood;
    let caps = (sc.alpha * w - stand.foliage).max(0.0).min(sc.cap_flush_share(mu) * sc.foliage_rate * w * dt);
    let wood = (sc.wood_capacity(held) - w).max(0.0).min(sc.wood_rate * w * dt);
    sc.maintenance * upkeep * w * dt + (1.0 + sc.build) * (caps + wood)
        + (sc.reserve_cap * w - stand.reserve).max(0.0)
}

/// [`feed`]'s wants, filed by `(ground index, pool)` and within one pool in the order the
/// parts hold them.
fn file_by_pool(parts: &[Vec<Want>], grounds: usize) -> Vec<Want> {
    let key = |w: &Want| {
        2 * w.gi
            + match w.pool {
                Pool::DeadWood => 0,
                Pool::Litter => 1,
            }
    };
    let n: usize = parts.iter().map(Vec::len).sum();
    let mut out = Vec::with_capacity(n);
    if n == 0 {
        return out;
    }
    // Few wants against a long ground list (a spread step's slice): the stable sort by the
    // same key files them in the same order without a count per ground entry.
    if n.saturating_mul(16) < grounds {
        out.extend(parts.iter().flatten().copied());
        out.sort_by_key(key);
        return out;
    }
    let mut start = vec![0u32; 2 * grounds + 1];
    for w in parts.iter().flatten() {
        start[key(w) + 1] += 1;
    }
    for k in 0..2 * grounds {
        start[k + 1] += start[k];
    }
    let blank = Want {
        gi: 0,
        pool: Pool::DeadWood,
        rank: 0,
        want: 0.0,
    };
    out.resize(n, blank);
    for w in parts.iter().flatten() {
        let k = key(w);
        out[start[k] as usize] = *w;
        start[k] += 1;
    }
    out
}

/// Every ground entry filed by its column, ascending `y` within a column (the ground is
/// site-sorted, and a stable counting sort keeps that): a site lookup reads one short
/// column instead of binary-searching the whole ground, which is what a mycelium box of a
/// hundred-odd sites per saprotroph was doing.
struct GroundIndex {
    width: usize,
    depth: usize,
    /// Per column `z * width + x` (`width * depth + 1`), its first entry.
    start: Vec<u32>,
    /// `(y, ground index)`.
    entries: Vec<(u32, u32)>,
}

impl GroundIndex {
    fn build(ground: &[Ground], width: u32, depth: u32) -> GroundIndex {
        let (width, depth) = (width as usize, depth as usize);
        let column = |site: Site| {
            let (x, z) = (site.x as usize, site.z as usize);
            (x < width && z < depth).then_some(z * width + x)
        };
        let mut start = vec![0u32; width * depth + 1];
        for g in ground {
            if let Some(c) = column(g.site) {
                start[c + 1] += 1;
            }
        }
        for c in 0..width * depth {
            start[c + 1] += start[c];
        }
        let mut fill = start.clone();
        let mut entries = vec![(0u32, 0u32); start[width * depth] as usize];
        for (gi, g) in ground.iter().enumerate() {
            if let Some(c) = column(g.site) {
                entries[fill[c] as usize] = (g.site.y, gi as u32);
                fill[c] += 1;
            }
        }
        GroundIndex {
            width,
            depth,
            start,
            entries,
        }
    }

    /// Column `c`'s range of `entries`.
    fn range(&self, c: usize) -> std::ops::Range<usize> {
        self.start[c] as usize..self.start[c + 1] as usize
    }

    /// Column `(x, z)`'s entries, `(y, ground index)` ascending in `y`.
    fn column(&self, x: usize, z: usize) -> &[(u32, u32)] {
        if x >= self.width || z >= self.depth {
            return &[];
        }
        let c = z * self.width + x;
        &self.entries[self.range(c)]
    }

    /// The ground index of `site`, as `ground.binary_search_by_key(&site, ..).ok()`.
    fn get(&self, site: Site) -> Option<usize> {
        let (x, z) = (site.x as usize, site.z as usize);
        if x >= self.width || z >= self.depth {
            return None;
        }
        let c = z * self.width + x;
        self.entries[self.range(c)]
            .iter()
            .find(|e| e.0 == site.y)
            .map(|e| e.1 as usize)
    }
}

/// Which of a site's two dead pools a saprotroph's withdrawal reads. Ordered, because the
/// withdrawals are grouped by `(site, pool)` and the grouping needs a total order;
/// carrion is not a member, being out of a saprotroph's scope this round.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Pool {
    DeadWood,
    Litter,
}

impl Pool {
    fn held(self, g: &Ground) -> f64 {
        match self {
            Pool::DeadWood => g.dead_wood,
            Pool::Litter => g.litter,
        }
    }

    fn take(self, g: &mut Ground, want: f64) -> Option<Taken> {
        crate::spread::ground_mark(g.site);
        match self {
            Pool::DeadWood => crate::take_pool(
                &mut g.dead_wood,
                &mut g.dead_wood_mineral,
                &mut g.dead_wood_energy,
                want,
            ),
            Pool::Litter => crate::take_pool(
                &mut g.litter,
                &mut g.litter_mineral,
                &mut g.litter_energy,
                want,
            ),
        }
    }
}

/// One saprotroph's claim on one pool: the ground entry, which pool of it, the stand, and
/// what that stand asked of it this tick.
#[derive(Clone, Copy, Debug)]
struct Want {
    gi: usize,
    pool: Pool,
    /// Position in `FeedPlan::mine` and its result vector.
    rank: usize,
    want: f64,
}

/// What step 5b hands [`grow`] for one stand: everything the withdrawals took, and the
/// part of it that may become tissue.
///
/// The two are separate because the yield is a **per-pool** rule (see [`feed`]): the
/// organic matter, the mineral and the energy sum over the pools drawn on, while the
/// tissue is `yield_of` each withdrawal, summed. With one pool they are the same
/// arithmetic they always were.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Substrate {
    pub taken: Taken,
    pub gross: f64,
    /// The dead wood and litter its mycelium box held at [`feed`]'s read, before this
    /// tick's withdrawal: what [`SpeciesConfig::wood_capacity`] reads (GLOWCAP-3). Zero for a
    /// stand that asked nothing this tick (no moisture, no mycelium), which earns nothing to
    /// grow with either.
    pub held: f64,
}

/// The tissue one withdrawal may become: `substrate_yield` of its organic matter, bounded
/// by what its own energy pays for.
///
/// The `energy / e_v` bound is conservation and not a rule: the tissue this income becomes
/// holds `e_v` per unit, so building more of it than the substrate's own energy pays for
/// would create energy inside the system. At the placeholders it never binds on a declared
/// log — `e_v · yield` is 0.8 against a log's own 2.0 per unit — and it binds exactly when
/// a pool was laid with less energy in it than the tissue it would become: a log with
/// nothing in it to eat, or litter whose `e_d_max` cap threw energy away before the fungus
/// arrived.
fn yield_of(sc: &SpeciesConfig, taken: Taken) -> f64 {
    let e_v = sc.energy_density;
    (sc.substrate_yield.clamp(0.0, 1.0) * taken.organic)
        .min(if e_v > 0.0 {
            taken.energy / e_v
        } else {
            f64::INFINITY
        })
        .max(0.0)
        .min(taken.organic)
}

/// Split one pool's withdrawal among its demanders, proportional to demand in all three
/// currencies, with the **last** demander taking each remainder. The shares come back in
/// `wants` order, in `shares`, which is cleared first.
///
/// The remainder rule is what [`split_proportional`] alone cannot give: water's shares are
/// not in a ledger, and these are, so what the pool lost and what the stands received have
/// to agree to the bit rather than to a few ulps. With one demander — which is the common
/// case — it hands over the whole [`Taken`].
fn split_shares(taken: Taken, wants: &[Want], shares: &mut Vec<Taken>) {
    shares.clear();
    let total: f64 = wants.iter().map(|w| w.want).sum();
    let (mut o, mut m, mut e) = (taken.organic, taken.mineral, taken.energy);
    for (k, w) in wants.iter().enumerate() {
        let share = if k + 1 == wants.len() {
            Taken {
                organic: o.max(0.0),
                mineral: m.max(0.0),
                energy: e.max(0.0),
            }
        } else {
            Taken {
                organic: split_proportional(taken.organic, w.want, total).min(o.max(0.0)),
                mineral: split_proportional(taken.mineral, w.want, total).min(m.max(0.0)),
                energy: split_proportional(taken.energy, w.want, total).min(e.max(0.0)),
            }
        };
        o -= share.organic;
        m -= share.mineral;
        e -= share.energy;
        shares.push(share);
    }
}

// ------------------------------------------- 6. income, growth, senescence, death

/// Multiplier on plant maintenance at `t_c` in a climate whose mean is `t_mean_c`, with
/// `q10` the factor per 10 °C ([`FloraConfig::upkeep_q10`]).
pub fn upkeep_factor(t_c: f64, t_mean_c: f64, q10: f64) -> f64 {
    q10.powf((t_c - t_mean_c) / 10.0)
}

/// **Runner support** ([`SpeciesConfig::runner_support_s`]): each runner daughter still
/// tied to its parent ([`Stand::support`]) is paid
/// [`SpeciesConfig::runner_support_share`] of this tick's shortfall — its upkeep
/// (maintenance at this tick's temperature and night, plus the construction of replacing
/// the foliage it sheds) less its income (this tick's light, daylight, moisture, aeration
/// stress and site mineral) — out of the parent's reserve above the parent's donor floor
/// (`donor_reserve_floor · reserve_cap · W`, the floor propagules are funded above), so the
/// parent never goes below it. The organic matter moves reserve to reserve with its share
/// of the parent's mineral: an internal transfer, booked in
/// [`FloraLedger::runner_support_organic`] / `_mineral`.
///
/// The tie ends when the daughter is established — past its seedling size
/// ([`SpeciesConfig::seedling_below`]) with its own income paying its upkeep at full
/// daylight ([`break_even_cover`] at least one): **weaned** — or when its time runs out or
/// the parent is gone (**ended**). A seedling that pays by day is still carried through
/// the night: its shortfall then is its whole upkeep.
fn support_runners(flora: &mut Flora, light: &[f64], moisture: &[Drink], climate: Climate, act: &Active) {
    let Flora {
        config,
        stands,
        ground,
        ledger,
        spread_edits,
        ..
    } = flora;
    let mine = crate::spread::mine(act, spread_edits, stands);
    if light.len() != mine.len() || moisture.len() != mine.len() {
        return;
    }
    let Climate {
        daylight,
        upkeep,
        night,
        ..
    } = climate;
    // A spread step (PLANT-SPREAD) reads its own slice's daughters; a parent over the edge
    // pays from its reserve as it stands.
    let mut over_edge: Vec<std::ops::Range<usize>> = Vec::new();
    for (m, &si) in mine.iter().enumerate() {
        let i = si as usize;
        let Some(tie) = stands[i].support else {
            continue;
        };
        let d = stands[i];
        let dt = span_dt(flora.tick - d.last_step_tick);
        let sc = config.species(d.species);
        let slot = d.species.index();
        // The parent by identity on its face: it may hold either plant place there.
        let parent = crate::on_site(stands, tie.parent_site).find(|&j| stands[j].id == tie.parent && j != i);
        let Some(j) = parent else {
            stands[i].support = None;
            ledger.runner_support_ended[slot] += 1;
            continue;
        };
        let n = match ground.binary_search_by_key(&d.site, |g| g.site) {
            Ok(gi) => ground[gi].mineral,
            Err(_) => config.initial_mineral,
        };
        let f = monod(sc, n);
        let mu = moisture[m].moisture * (1.0 - d.aeration_stress).clamp(0.0, 1.0);
        let l = light[m];
        let prod = if sc.trophic == Trophic::Photo { config.productivity_scale.max(0.0) } else { 1.0 };
        // Established: past its seedling size ([`SpeciesConfig::seedling_below`]) and
        // paying its own upkeep at full daylight.
        if d.wood >= sc.seedling_below * sc.alive_min && prod * break_even_cover(sc, d.wood, d.foliage, l, mu, f) >= 1.0 {
            stands[i].support = None;
            ledger.runner_weaned[slot] += 1;
            continue;
        }
        if !d.cured {
            let need = (sc.maintenance * upkeep * night * d.wood
                + (1.0 + sc.build) * sc.senescence * d.foliage)
                * dt;
            let income = sc.assimilation * prod * l * d.foliage * daylight * mu * f * dt;
            let want = sc.runner_support_share.max(0.0) * (need - income).max(0.0);
            let p = stands[j];
            let psc = config.species(p.species);
            let floor = psc.donor_reserve_floor * psc.reserve_cap * p.wood;
            let pay = want.min((p.reserve - floor).max(0.0));
            if pay > 0.0 {
                let before = stands[j].material();
                stands[j].reserve -= pay;
                let mineral = pull_mineral(&mut stands[j], before, pay);
                if !act.has(stands[j].site) {
                    over_edge.push(j..j + 1);
                }
                stands[i].reserve += pay;
                stands[i].mineral += mineral;
                ledger.runner_support_organic[slot] += pay;
                ledger.runner_support_mineral[slot] += mineral;
            }
        }
        let left = tie.left_s - dt;
        if left <= 0.0 {
            stands[i].support = None;
            ledger.runner_support_ended[slot] += 1;
        } else if let Some(t) = stands[i].support.as_mut() {
            t.left_s = left;
        }
    }
    // A parent over a spread step's edge paid from its reserve: it is read afresh.
    over_edge.sort_unstable_by_key(|r| r.start);
    over_edge.dedup();
    crate::spread::reread(spread_edits, over_edge);
}

/// What the world's clock and air ask of every plant this tick, stands and vines alike.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Climate {
    /// The share of the light it stands in the day lets a plant use: smooth through
    /// twilight, always 1 with the day clock off, times the light the near sun brings
    /// (`World::life_light`; the daylight exactly at a light effect of 0).
    pub(crate) daylight: f64,
    /// Maintenance's Q10 factor around the climate's mean temperature ([`upkeep_factor`]).
    pub(crate) upkeep: f64,
    /// The plant night rule: maintenance and leaf loss at `plant_night_factor` of their
    /// daytime rate while it is dark (`World::plant_night_scale`).
    pub(crate) night: f64,
    /// Seconds to the ecological dawn while the sun is down (`World::life_to_dawn_s`),
    /// `None` by day and with the clock off: the plants' night budget runs only on `Some`.
    pub(crate) to_dawn_s: Option<f64>,
    /// The world's seed mixed with its tick: the key of this tick's keyed draws that have
    /// no place of their own to key by (a lanternberry's rest between crops).
    pub(crate) draw_key: u64,
    /// The seconds this plant step covers ([`FloraConfig::step_every`] ticks): every rate
    /// below is per second and is applied over it.
    pub(crate) dt: f64,
}

impl Climate {
    pub(crate) fn of(world: &World, upkeep_q10: f64) -> Climate {
        Climate {
            daylight: world.life_light(),
            upkeep: upkeep_factor(
                world.life_temperature_c(),
                world.config().climate.temperature_c,
                upkeep_q10,
            ),
            night: world.plant_night_scale(),
            to_dawn_s: world.life_to_dawn_s(),
            draw_key: mix(world.config().seed ^ mix(world.tick())),
            dt: DT,
        }
    }
}

fn grow(
    flora: &mut Flora,
    world: &World,
    light: &[f64],
    room: &[f64],
    climate: Climate,
    drink: &[Drink],
    substrate: &[Substrate],
    threads: usize,
    act: &Active,
) {
    let Flora {
        config,
        stands,
        ground,
        ledger,
        death_log,
        field,
        tick,
        spread_edits,
        ..
    } = flora;
    // The stands this step grows (PLANT-SPREAD: one slice's, or all), ascending.
    cubarium_voxel::voxel_seq!(gsp, "grow.mine_slots");
    let mine = crate::spread::mine(act, spread_edits, stands);
    // Every stand's ground slot first — a stand's growth draws on its site's pool and
    // drops its litter there — then each stand's slot index. Both lists are site-sorted,
    // so one walk finds them all, and a stand's slot index rises with its own.
    let slots = stand_slots(ground, stands, &mine, threads);

    // Every stand grows on its own stand and its own site's ground, so chunks of stands
    // split cleanly: a chunk's slots are a run of the ground no other chunk touches. Each
    // stand's ledger lines are kept in the order it booked them and folded below in stand
    // order, which is the one-pass loop's order. `books`, `dying` and `slots` are by
    // position `m` in `mine`.
    cubarium_voxel::voxel_seq_next!(gsp, "grow.stands");
    let n = mine.len();
    let mut books = vec![Booked::default(); n];
    let mut dying = vec![None::<DeathCause>; n];
    // Gather only this step's stands, in rank order. A chunk can cross slabs
    // and gaps between active tiles without creating a task for each run.
    let mut selected = stands.selected_mut(&mine);
    {
        let config = &*config;
        let chunks = chunk_count(n, threads);
        let per = n.div_ceil(chunks.max(1)).max(1);
        let mut work = Vec::with_capacity(chunks);
        let (mut st, mut gr, mut bk, mut dy) = (
            &mut selected[..],
            &mut ground[..],
            &mut books[..],
            &mut dying[..],
        );
        let mut ground_base = 0;
        let mut first = 0;
        while first < n {
            // A chunk ends between faces, never between a face's plant and its fungus:
            // both grow on the one ground slot, which only one chunk may hold.
            let mut last = (first + per).min(n);
            while last < n && slots[last] == slots[last - 1] {
                last += 1;
            }
            let (s_here, s_rest) = std::mem::take(&mut st).split_at_mut(last - first);
            let (b_here, b_rest) = std::mem::take(&mut bk).split_at_mut(last - first);
            let (d_here, d_rest) = std::mem::take(&mut dy).split_at_mut(last - first);
            // This chunk's ground runs up to the next chunk's first slot (the whole
            // step's chunks tile the ground), or to past its own last slot.
            let ground_end = if last < n && mine[last] == mine[last - 1] + 1 {
                slots[last]
            } else if last < n {
                slots[last - 1] + 1
            } else if act.is_all() {
                ground_base + gr.len()
            } else {
                slots[last - 1] + 1
            };
            let g_from = slots[first].min(ground_end);
            let g_from = if act.is_all() { ground_base } else { g_from };
            let (_, g_rest) = std::mem::take(&mut gr).split_at_mut(g_from - ground_base);
            let (g_here, g_rest) = g_rest.split_at_mut(ground_end - g_from);
            #[cfg(test)]
            if (first + 1..last).any(|m| mine[m] != mine[m - 1] + 1) {
                finish_count(FinishCount::GrowChunksOverGaps, u64::from(chunks > 1));
            }
            work.push((first, s_here, g_here, g_from, b_here, d_here));
            st = s_rest;
            bk = b_rest;
            dy = d_rest;
            gr = g_rest;
            ground_base = ground_end;
            first = last;
        }
        let run = |(first, stands, ground, base, books, dying): (
            usize,
            &mut [&mut Stand],
            &mut [Ground],
            usize,
            &mut [Booked],
            &mut [Option<DeathCause>],
        )| {
            for (k, stand) in stands.iter_mut().enumerate() {
                let m = first + k;
                let dt = span_dt(*tick - stand.last_step_tick);
                dying[k] = grow_stand_room(
                    config,
                    stand,
                    &mut ground[slots[m] - base],
                    light[m],
                    room.get(m).copied().unwrap_or(1.0),
                    Climate { dt, ..climate },
                    drink[m],
                    substrate[m],
                    &mut books[k],
                );
            }
        };
        #[cfg(feature = "parallel")]
        if work.len() > 1 {
            let pool = bevy_tasks::ComputeTaskPool::get_or_init(|| {
                bevy_tasks::TaskPoolBuilder::new()
                    .num_threads(threads)
                    .build()
            });
            let run = &run;
            pool.scope(|scope| {
                for w in work.drain(..) {
                    scope.spawn(async move { run(w) });
                }
            });
        }
        for w in work {
            run(w);
        }
    }
    cubarium_voxel::voxel_seq_next!(gsp, "grow.books");
    for (b, s) in books.iter().zip(&selected) {
        b.apply(ledger);
        let line = &mut ledger.night_spend[s.species.index()];
        for k in 0..3 {
            line[k] += b.night[k];
        }
        ledger.foliage_built[s.species.index()] += b.built;
        ledger.stand_respired[s.species.index()] += b.respired[..b.respired_n as usize].iter().sum::<f64>();
        ledger.shed_organic[s.species.index()] += b.shed;
        ledger.sun_dried[s.species.index()] += b.sun;
        if let Some((visited, organic)) = b.crop_set {
            ledger.crops_set[usize::from(visited)] += 1;
            ledger.fruit_set[usize::from(visited)] += organic;
            ledger.crops_set_by[s.species.index()][usize::from(visited)] += 1;
            ledger.fruit_set_by[s.species.index()][usize::from(visited)] += organic;
        }
        ledger.fruit_overhead += b.overhead;
        ledger.fruit_fell[s.species.index()] += b.fell;
        ledger.fruit_made[s.species.index()] += b.made;
        ledger.nectar_made += b.nectar;
    }
    // BLOOMCROWN-FRUIT: a fallen crop's seed lands in its own site's bank (the site the
    // stand grew on, which its growth alone wrote), in stand order; a bank that was empty
    // joins the check wheel below.
    let mut sown_sites: Vec<Site> = Vec::new();
    for (m, (b, s)) in books.iter().zip(&selected).enumerate() {
        let [so, sm] = b.sown;
        if !(so > 0.0) {
            continue;
        }
        let k = s.species.index();
        let sc = config.species(s.species);
        let g = &mut ground[slots[m]];
        ledger.fruit_sown[k] += so;
        if crate::groundcover::in_field(config, s.species) {
            crate::groundcover_spread::add_seed(field, g.site, s.species, so, sm);
        } else {
            if g.seeds.is_empty() {
                sown_sites.push(g.site);
            }
            crate::seeds::add_cohort(g, s.species, so, sm, *tick, sc);
        }
        let package = crate::seeds::package_of(sc);
        if package > 0.0 {
            ledger.seeds_landed[k] += (so / package).round() as u64;
        }
    }
    for (b, s) in books.iter().zip(&selected) {
        let k = s.species.index();
        ledger.cures[k] += u64::from(b.cured);
        ledger.cure_wakes[k] += u64::from(b.woke);
        ledger.cure_shed_organic[k] += b.cure_shed;
    }
    let dead: Vec<usize> = (0..n).filter(|&m| dying[m].is_some()).map(|m| mine[m] as usize).collect();

    cubarium_voxel::voxel_seq_next!(gsp, "grow.deaths");
    let view = world.view();
    for &si in dead.iter().rev() {
        let m = mine.binary_search(&(si as u32)).expect("a grown stand");
        let cause = dying[m].expect("dying");
        die(config, &view, &stands[si], ground, ledger, cause, death_log);
    }
    cubarium_voxel::voxel_seq_next!(gsp, "grow.remove");
    stands.remove_at(&dead);
    crate::spread::removed(spread_edits, stands, &dead);
    cubarium_voxel::voxel_seq_next!(gsp, "grow.places");
    // Growth moved the crowns and deaths emptied places: each face's plants by height.
    settle_places_in(config, stands, ledger, act, spread_edits);
    for site in sown_sites {
        crate::seeds::schedule(flora, site);
    }
}

/// One stand's ledger lines from [`grow_stand`], in the order it booked them, so that
/// folding them stand by stand adds every number to the ledger exactly where the one-pass
/// loop did.
#[derive(Clone, Copy, Default)]
pub(crate) struct Booked {
    pub(crate) fixed: f64,
    light: f64,
    /// The seep's organic matter, mineral and energy ([`SpeciesConfig::dark_uptake_per_s`]).
    seep: [f64; 3],
    respired: [f64; 3],
    respired_n: u8,
    heat: [f64; 6],
    heat_n: u8,
    /// The night budget's spend on `[reflush, nectar, fruit]` (1b), the reflush with its
    /// construction respiration: `FloraLedger::night_spend`'s line for this stand.
    night: [f64; 3],
    /// Foliage built this tick (`FloraLedger::foliage_built`) and foliage shed to the
    /// litter (`FloraLedger::shed_organic`), this stand's line.
    built: f64,
    shed: f64,
    /// Curing this tick: the stand cured (and dropped `cure_shed` of foliage), or woke.
    cured: bool,
    woke: bool,
    cure_shed: f64,
    /// Cap tissue and mycelium the sun dried to the litter (`FloraLedger::sun_dried`).
    sun: f64,
    /// FLOWER-FRUIT: a crop set this tick, `(visited, organic)` (`FloraLedger::crops_set`,
    /// `fruit_set`), and the fruit's overhead respired (`FloraLedger::fruit_overhead`).
    crop_set: Option<(bool, f64)>,
    overhead: f64,
    /// NUTS: the uneaten crop fallen to the litter this tick, organic (`FloraLedger::fruit_fell`).
    fell: f64,
    /// BLOOMCROWN-FRUIT: the fruit hung this tick (`FloraLedger::fruit_made`), and the fallen
    /// crop's seed, `[organic, mineral]`, sown into this stand's own site's bank
    /// ([`SpeciesConfig::fruit_fall_seed_share`], `FloraLedger::fruit_sown`).
    made: f64,
    sown: [f64; 2],
    /// ARRIVAL: nectar made this tick (`FloraLedger::nectar_made`).
    nectar: f64,
}

impl Booked {
    fn respired(&mut self, v: f64) {
        self.respired[self.respired_n as usize] = v;
        self.respired_n += 1;
    }

    fn heat(&mut self, v: f64) {
        self.heat[self.heat_n as usize] = v;
        self.heat_n += 1;
    }

    fn apply(&self, ledger: &mut FloraLedger) {
        // A saprotroph books no assimilation: adding its zero changes nothing.
        ledger.fixed_in += self.fixed;
        ledger.light_in += self.light;
        ledger.seep_organic_in += self.seep[0];
        ledger.seep_mineral_in += self.seep[1];
        ledger.seep_energy_in += self.seep[2];
        for &r in &self.respired[..self.respired_n as usize] {
            ledger.respired_out += r;
        }
        for &h in &self.heat[..self.heat_n as usize] {
            ledger.heat_out += h;
        }
    }
}

/// Each of the stands `mine`'s ground slot index, a slot made first for every site that
/// has none ([`ensure_slots`]). PAR-FINISH: the walks run on the workers, a piece of `mine`
/// each, every piece's walk starting from a binary search; a walk only reads, and the first
/// index not below a site is the same however the walk reached it.
fn stand_slots(ground: &mut Vec<Ground>, stands: &StandStore, mine: &[u32], threads: usize) -> Vec<usize> {
    let find = |ground: &[Ground]| -> Vec<usize> {
        let parts = for_pieces(mine.len(), threads, MIN_CHUNK, 1, |range| {
            let mut out = Vec::with_capacity(range.len());
            let mut k = mine.get(range.start).map_or(0, |&si| ground.partition_point(|g| g.site < stands[si as usize].site));
            for s in mine[range].iter().map(|&si| &stands[si as usize]) {
                k = gallop(ground, k, s.site);
                out.push(k);
            }
            out
        });
        parts.concat()
    };
    let at = find(ground);
    let n = ground.len();
    let whole = mine.iter().zip(&at).all(|(&si, &k)| k < n && ground[k].site == stands[si as usize].site);
    if whole {
        return at;
    }
    ensure_slots(ground, stands, mine, &at);
    let slots = find(ground);
    debug_assert!(mine.iter().zip(&slots).all(|(&si, &k)| ground[k].site == stands[si as usize].site));
    slots
}

/// Make a ground slot for every stand's site that has none: a merge of the two
/// site-sorted lists. A plant and a fungus on one face share its one slot. `at`: each
/// stand's first ground index not below its site.
fn ensure_slots(ground: &mut Vec<Ground>, stands: &StandStore, mine: &[u32], at: &[usize]) {
    let mut missing: Vec<Site> = Vec::new();
    for (s, &k) in mine.iter().map(|&si| &stands[si as usize]).zip(at) {
        if (k >= ground.len() || ground[k].site != s.site) && missing.last() != Some(&s.site) {
            missing.push(s.site);
        }
    }
    if missing.is_empty() {
        return;
    }
    for &site in &missing {
        crate::spread::ground_mark(site);
    }
    let old = std::mem::take(ground);
    ground.reserve(old.len() + missing.len());
    let mut fresh = missing.into_iter().peekable();
    for g in old {
        while let Some(site) = fresh.next_if(|site| *site < g.site) {
            ground.push(Ground::new(site, 0.0));
        }
        ground.push(g);
    }
    ground.extend(fresh.map(|site| Ground::new(site, 0.0)));
}

/// The first index at or after `from` whose ground site is not below `site` (`ground` is
/// site-sorted): galloping from `from`, so a walk over a spread step's few sites in order
/// reads a few entries each instead of every entry between them (PLANT-SPREAD D).
pub(crate) fn gallop(ground: &[Ground], from: usize, site: Site) -> usize {
    let n = ground.len();
    if from >= n || ground[from].site >= site {
        return from.min(n);
    }
    // ground[lo].site < site; widen until ground[hi].site >= site or the end.
    let (mut lo, mut step) = (from, 1usize);
    let mut hi = from + 1;
    while hi < n && ground[hi].site < site {
        lo = hi;
        step *= 2;
        hi = (from + step).min(n);
    }
    lo + 1 + ground[lo + 1..hi].partition_point(|g| g.site < site)
}

/// **Photosynthesis**, the income function of a stand and of the latticevine:
/// `assimilation` per unit of lit foliage per second, times the day, the root's moisture
/// ramp and whatever else limits it — aeration and the mineral Monod for a stand, the
/// share of its water demand met for the vine. Organic units this tick.
pub(crate) fn photosynthesis(
    assimilation: f64,
    lit_foliage: f64,
    daylight: f64,
    moisture: f64,
    limit: f64,
    dt: f64,
) -> f64 {
    (assimilation * lit_foliage * daylight * moisture * limit * dt).max(0.0)
}

/// **Saprotrophy**, a fungus's income function: the dead wood and litter [`feed`] already
/// took out of the pools for it. Its yield `gross` ([`yield_of`], pool by pool) is income;
/// the rest is respired **at once** — it has left the pool and is not tissue — with the
/// energy the income does not carry as heat. There is no demand cap: what the stand cannot
/// spend is respired at the budget's close. Returns the income and the mineral that
/// arrived with it.
fn saprotrophy(substrate: Substrate, e_v: f64, book: &mut Booked) -> (f64, f64) {
    let Substrate { taken, gross, .. } = substrate;
    let gross = gross.max(0.0).min(taken.organic);
    book.respired((taken.organic - gross).max(0.0));
    book.heat((taken.energy - e_v * gross).max(0.0));
    (gross, taken.mineral)
}

/// §4.1–4.6 for one stand on its own site's ground `g`: the loop body of [`grow`]. Its
/// ledger lines go into `book`. Returns whether the stand dies (§4.7).
#[allow(clippy::too_many_arguments)]
pub(crate) fn grow_stand(
    config: &FloraConfig,
    stand: &mut Stand,
    g: &mut Ground,
    light: f64,
    climate: Climate,
    drink: Drink,
    substrate: Substrate,
    book: &mut Booked,
) -> bool {
    grow_stand_cause(config, stand, g, light, climate, drink, substrate, book).is_some()
}

/// [`grow_stand`], saying what killed the stand.
#[allow(clippy::too_many_arguments)]
pub(crate) fn grow_stand_cause(
    config: &FloraConfig,
    stand: &mut Stand,
    g: &mut Ground,
    light: f64,
    climate: Climate,
    drink: Drink,
    substrate: Substrate,
    book: &mut Booked,
) -> Option<DeathCause> {
    grow_stand_room(config, stand, g, light, 1.0, climate, drink, substrate, book)
}

/// [`grow_stand_cause`] with the stand's crown room `room` ([`crate::room`], `0..=1`): its
/// foliage capacity, and the level its reserve reflushes to, are `room` of what its wood
/// gives (the light rule, Wrysk 2026-12-14). Its wood's upkeep is not.
#[allow(clippy::too_many_arguments)]
pub(crate) fn grow_stand_room(
    config: &FloraConfig,
    stand: &mut Stand,
    g: &mut Ground,
    light: f64,
    room: f64,
    climate: Climate,
    drink: Drink,
    substrate: Substrate,
    book: &mut Booked,
) -> Option<DeathCause> {
    let room = if room.is_finite() { room.clamp(0.0, 1.0) } else { 1.0 };
    let Climate {
        daylight,
        upkeep,
        night,
        to_dawn_s,
        draw_key,
        dt,
    } = climate;
    let species = stand.species;
    let sc = config.species(species);
    let e_v = sc.energy_density;
    let (w0, p0, q0) = (stand.wood, stand.foliage, stand.reserve);
    let l_eff = light;
    let mu = drink.moisture;
    stand.light = l_eff;
    stand.moisture = mu;
    stand.water_m3 = drink.taken_m3;

    // ---- aeration stress, from the same pre-withdrawal read `μ` came from. It
    // closes on the level the root box's saturated fraction asks for — up at
    // `stress_rate_per_s`, down at `relax_rate_per_s`, both as a fraction of the
    // gap per second — and it is applied to *this* tick's income: the water was read
    // before anything was withdrawn, so the stress and the moisture describe one
    // moment.
    let saturated = drink.saturated;
    let target = aeration_target(saturated, sc);
    let was = stand.aeration_stress;
    // Exponential closure, so the step size does not change where it ends up.
    let stress = if target > was {
        (was + decay_share(sc.stress_rate_per_s, dt) * (target - was)).clamp(0.0, 1.0)
    } else if target < was {
        (was - decay_share(sc.relax_rate_per_s, dt) * (was - target)).clamp(0.0, 1.0)
    } else {
        was
    };
    stand.aeration_stress = stress;

    // ---- 4.0 curing (drought dormancy, [`SpeciesConfig::cure_after_s`]): a green stand
    // dry below `cure_water` for `cure_after_s` cures — drops `cure_shed` of its foliage
    // to the litter and goes dormant — and a cured stand wakes at `cure_resume_water` and
    // regrows by the ordinary rules below (the reflush from its reserve). While cured it
    // runs [`dormant`] instead of the rest of this function.
    //
    // A green stand's clock also runs while its root box is below `cure_resume_water` and
    // the income its water lets it earn cannot pay its upkeep ([`water_short`],
    // [`SpeciesConfig::cure_cover`]): it goes dormant on its reserve instead of starving.
    //
    // A rootstock species ([`SpeciesConfig::rootstock_after_s`]) runs the same dormancy on
    // its water band instead ([`rootstock_step`]): out of it for `rootstock_after_s` its
    // shoots die back, and back in it the stand wakes.
    if sc.rootstock_after_s > 0.0 && sc.trophic == Trophic::Photo {
        match rootstock_step(sc, stand.cured, &mut stand.dry_s, drink.out_of_band, dt) {
            CureStep::Green => {}
            CureStep::Wake => {
                stand.cured = false;
                book.woke = true;
            }
            CureStep::Dormant => return dormant(config, stand, g, upkeep * night, book, dt),
            CureStep::Cure => {
                cure(config, stand, g, book);
                return dormant(config, stand, g, upkeep * night, book, dt);
            }
        }
    } else if sc.cure_after_s > 0.0 && sc.trophic == Trophic::Photo {
        let read = CureRead {
            available: drink.available,
            moisture: mu,
            light_eff: l_eff,
            stress,
            mineral: g.mineral,
            wood: stand.wood,
            foliage: stand.foliage,
        };
        match cure_step(sc, stand.cured, &mut stand.dry_s, &read, dt) {
            CureStep::Green => {}
            CureStep::Wake => {
                trace_cure("wake", stand, &read, climate);
                stand.cured = false;
                book.woke = true;
            }
            CureStep::Dormant => return dormant(config, stand, g, upkeep * night, book, dt),
            CureStep::Cure => {
                let clause = if read.available < sc.cure_water { "low_water" } else { "water_short" };
                trace_cure(clause, stand, &read, climate);
                cure(config, stand, g, book);
                return dormant(config, stand, g, upkeep * night, book, dt);
            }
        }
    }

    // ---- 4.1 income, 4.2 demands
    //
    // Income and every demand read the **site's** mineral pool `N`. A photosynthetic
    // stand's income is gated by it as a whole — the part that pays maintenance too — so
    // a stand rich in its own mineral still fixes nothing on a bare pool: `Stand::mineral`
    // is an inventory, not a usable reserve.
    let n0 = g.mineral;
    let p_cap = sc.alpha * w0 * room;
    let q_max = sc.reserve_cap * w0;
    // Maintenance alone follows the temperature; growth respiration does not. A
    // photosynthetic stand's maintenance and senescence also follow the night rule
    // (`World::plant_night_scale`); a saprotroph's do not.
    let night = match sc.trophic {
        Trophic::Photo => night,
        Trophic::Saprotroph => 1.0,
    };
    let m = sc.maintenance * upkeep * night * w0 * dt;
    // Exposed surface mycelium cannot rebuild while it is drying. Substrate uptake
    // still pays upkeep, and unspent income follows the ordinary respiration book.
    let growing = !(sc.trophic == Trophic::Saprotroph && sc.sun_mycelium_loss_per_s > 0.0
        && l_eff > sc.sun_shade_max && daylight > 0.0);
    let prod = if sc.trophic == Trophic::Photo { config.productivity_scale.max(0.0) } else { 1.0 };
    // GLOWCAP-3: a saprotroph's caps flush only on damp ground ([`SpeciesConfig::cap_flush_share`],
    // 1 for a plant and with the knob off), and its mycelium's room follows the food in its
    // box ([`SpeciesConfig::wood_capacity`], `wood_max` for a plant and with the knob off).
    let d_p = if growing {
        (p_cap - p0).max(0.0).min(sc.cap_flush_share(mu) * sc.foliage_rate * prod * w0 * dt)
    } else {
        0.0
    };
    let d_w = if growing { (sc.wood_capacity(substrate.held) - w0).max(0.0).min(sc.wood_rate * prod * w0 * dt) } else { 0.0 };
    let d_q = (q_max - q0).max(0.0);
    let (a, arrived_mineral) = match sc.trophic {
        Trophic::Photo => {
            let monod = if n0 + sc.nutrient_half > 0.0 {
                n0 / (n0 + sc.nutrient_half)
            } else {
                0.0
            };
            // Capped by the pool's draw rate, by the tissue the pool can pay `n_tissue`
            // for, and by what the stand can spend: light not captured is never fixed,
            // so there is nothing to respire.
            let a = photosynthesis(
                sc.assimilation * prod,
                l_eff * p0,
                daylight,
                mu,
                (1.0 - stress) * monod,
                dt,
            )
            .min(sc.nutrient_draw_max * n0 * dt)
            .min(tissue_funded(n0, sc.n_tissue))
            .max(0.0)
            .min(m + (1.0 + sc.build) * (d_p + d_w) + d_q);
            book.fixed = a;
            book.light = e_v * a;
            (a, 0.0)
        }
        Trophic::Saprotroph => {
            let (a, mineral) = saprotrophy(substrate, e_v, book);
            // The seep: a dark site's drip water, paid per unit of mycelium at its darkness
            // and `μ`, on top of the substrate, and capped like photosynthesis at what the
            // stand can spend this tick — what it cannot spend never arrives. It brings its
            // own mineral at `n_tissue` and its energy at `e_v`, booked as an input.
            let spend = m + (1.0 + sc.build) * (d_p + d_w) + d_q;
            let seep = (if sc.substrate_required { 0.0 } else { sc.dark_uptake_per_s * w0 * drink.darkness * mu * dt })
                .max(0.0)
                .min((spend - a).max(0.0));
            if seep > 0.0 {
                let n = sc.n_tissue.max(0.0) * seep;
                book.seep = [seep, n, e_v * seep];
                (a + seep, mineral + n)
            } else {
                (a, mineral)
            }
        }
    };

    // ---- 4.3 maintenance from income first, then reserve; 4.4a the mineral budget
    //
    // What may be built this tick is what the mineral that **arrived** with the income
    // (a saprotroph's, out of the log) plus the site's pool can pay `n_tissue` for. For a
    // photosynthetic stand §4.2's cap on `A` already keeps it so; for a saprotroph it is
    // the whole bound. The mineral of the reserve that maintenance burns stays in the
    // stand.
    let mut budget = Budget::new(a, tissue_funded(arrived_mineral + n0.max(0.0), sc.n_tissue));
    let unpaid = budget.upkeep(&mut stand.reserve, m).unpaid;

    // ---- 4.4 growth: reserve share, foliage, wood, then the rest to reserve
    //
    // Income nothing funds is respired at the close, with its energy as heat.
    let dq_s = budget.store((sc.reserve_share * budget.income).min(d_q));
    stand.reserve += dq_s;

    let dp_a = budget.build(d_p, sc.build);
    // **The night budget** (`design/ecology-timescales-2026-10-02.md` 1b): while the sun is
    // down on the ecological clock, a photosynthetic stand spends its reserve on the
    // reflush, then nectar, then fruit, out of one allowance this tick,
    // `max(0, Q − maintenance to dawn − floor) / max(to dawn, night_min_s) · dt`, `Q` the
    // reserve after this tick's maintenance. The maintenance to dawn is this tick's rate
    // carried to dawn, so a stand spending its allowance every tick meets dawn at its
    // floor. By day, and always with the clock off, `None`: today's rules.
    let mut night_left = match (sc.trophic, to_dawn_s) {
        (Trophic::Photo, Some(t)) => {
            let hold = m / dt * t + sc.night_floor * q_max;
            Some((stand.reserve - hold).max(0.0) / t.max(sc.night_min_s) * dt)
        }
        _ => None,
    };
    // By day a photosynthetic stand reflushes from its reserve only as far as the light
    // lets the new leaves earn. At night the light gate gives way to the night budget,
    // which pays the reflush first, construction respiration included. The reflush is
    // reserve turned into foliage, so its mineral is already in the stand.
    let flush_light = match (sc.trophic, night_left) {
        (Trophic::Photo, None) => daylight,
        _ => 1.0,
    };
    // The level it reflushes below and up to is `reflush_below` of [`SpeciesConfig::reflush_cap`]:
    // `alpha · W` once the stand is established, the leaf its seed gave it while it is not,
    // so the adult foliage capacity never spends a seedling's seed reserve.
    // The light rule: `room` of that level (a stand with its whole crown reflushes as before).
    let flush_to = sc.reflush_below * sc.reflush_cap(w0) * room;
    let dp_q = if p0 < flush_to {
        let mut want = ((d_p - dp_a) * flush_light).min((flush_to - p0 - dp_a).max(0.0));
        if let Some(left) = night_left {
            want = want.min(left / (1.0 + sc.build));
        }
        let x = budget.build_from(&mut stand.reserve, want, sc.build);
        if let Some(left) = night_left.as_mut() {
            let cost = (1.0 + sc.build) * x;
            *left = (*left - cost).max(0.0);
            book.night[0] += cost;
        }
        x
    } else {
        0.0
    };
    stand.foliage += dp_a + dp_q;
    book.built = dp_a + dp_q;
    // Where the new foliage goes: **bottom-up to each layer's capacity**, in
    // profile order, which is what makes a browsed plant refill its floor tissue
    // first and look browsed from below (decisions §4). The capacities are read at
    // the wood this tick started with, because `dw` below has not been applied yet.
    {
        let sc = config.species(species);
        let caps = sc.layer_capacities(stand.wood);
        let n = caps.len();
        crate::layers::fill_bottom_up(stand.layer_stocks_mut(n), &caps, dp_a + dp_q);
        stand.settle_layers(n);
    }

    let dw = budget.build(d_w, sc.build);
    stand.wood += dw;

    let dq_r = budget.store((d_q - dq_s).max(0.0));
    stand.reserve += dq_r;
    // Maintenance paid, construction on every unit built and the unfunded income: organic
    // matter out of the system, its energy as heat, no mineral.
    let respired = budget.close();
    book.respired(respired);
    book.heat(e_v * respired);

    // ---- 4.4b the crop opens (FLOWER-FRUIT, Wrysk 2026-10-09): a stand of a species that
    // hangs fruit, adult, its rest over, opens its flowers for `flower_s` — or, with no
    // flowering stage, sets a full crop at once.
    if stand.fruit_rest_s > 0.0 {
        stand.fruit_rest_s = (stand.fruit_rest_s - dt).max(0.0);
    } else if stand.crop.phase == CropPhase::Idle && sc.fruit_per_s > 0.0 && stand.profile_stage >= 1 {
        if sc.flower_s > 0.0 {
            stand.crop = Crop { phase: CropPhase::Flower, flower_left_s: sc.flower_s, visits: 0, to_make: 0.0 };
        } else {
            let water = fruit_water_share(sc, drink.available);
            if water > 0.0 {
                set_crop(stand, sc, false, water * (sc.fruit_cap * prod).max(0.0), book);
            } else {
                end_crop(stand, sc, draw_key);
            }
        }
    }

    // ---- 4.4c nectar (F1, predation-and-flight §3.7): an adult stand of a species that
    // makes it moves `nectar_per_s` of its reserve into its flowers in daylight, up to
    // `nectar_cap` — all the time for a species with no flowering stage (bloomcrown), only
    // while its crop's flowers are open for one with one (lanternberry). A move inside the
    // stand's material: no ledger line, and the mineral stays in `stand.mineral` until a
    // consumer takes the nectar.
    //
    // At night (1b) it is made at `night_bloom_scale` of the rate out of what the reflush
    // left of the night budget.
    //
    // BLOOMCROWN-FRUIT: between flowerings a species with a flowering stage makes a trickle,
    // `nectar_between_share` of the rate up to that share of the cap (0: none).
    let open = sc.flower_s <= 0.0 || stand.crop.phase == CropPhase::Flower;
    let nectar_share = if open { 1.0 } else { sc.nectar_between_share.clamp(0.0, 1.0) };
    if nectar_share > 0.0 && sc.nectar_per_s > 0.0 && prod > 0.0 && (daylight > 0.0 || night_left.is_some()) && stand.profile_stage >= 1 {
        let room = (nectar_share * sc.nectar_cap * prod - stand.nectar).max(0.0);
        let rate = nectar_share * prod * if night_left.is_some() { sc.nectar_per_s * sc.night_bloom_scale } else { sc.nectar_per_s };
        let make = (rate * dt).min(room).min(stand.reserve.max(0.0)).min(night_left.unwrap_or(f64::INFINITY));
        if make > 0.0 {
            stand.reserve -= make;
            stand.nectar += make;
            book.nectar += make;
            if let Some(left) = night_left.as_mut() {
                *left = (*left - make).max(0.0);
                book.night[1] += make;
            }
        }
    }

    // ---- 4.4d the fruit sets (pollination): when the flowers close, what nectar they
    // still hold goes back to the reserve (a move inside the stand), and the crop sets
    // `fruit_cap · (floor + (1 − floor) · min(1, visits / pollination_visits))`.
    if stand.crop.phase == CropPhase::Flower {
        stand.crop.flower_left_s -= dt;
        if stand.crop.flower_left_s <= 0.0 {
            stand.reserve += std::mem::replace(&mut stand.nectar, 0.0);
            let visits = stand.crop.visits;
            let share = pollinated_share(sc.pollination_floor, sc.pollination_visits, f64::from(visits));
            // FRUIT-RAIN: the set follows the root water; too dry to set any, the flowers
            // drop and the stand rests as after a crop.
            let water = fruit_water_share(sc, drink.available);
            if water > 0.0 {
                set_crop(stand, sc, visits > 0, water * share * (sc.fruit_cap * prod).max(0.0), book);
            } else {
                end_crop(stand, sc, draw_key);
            }
        }
    }

    // ---- 4.4e fruit (F3, predation-and-flight §3.7): a crop that has set makes its fruit
    // from the reserve in daylight (at night as nectar: the night scale, out of what is
    // left of the budget) at `fruit_per_s` until the set is made. Each unit of fruit costs
    // `fruit_cost` of reserve; the overhead beyond the fruit (flowers, stalk, building) is
    // respired, its energy as heat.
    //
    // The crop's clock runs from the set; at `fruit_drop_s` the whole uneaten crop falls to
    // this site's litter (with senescence, below), carrying `fruit_mineral_fraction` of
    // itself out of the stand's mineral. A crop ends when it falls or when it is eaten out
    // (its set made and nothing left hanging), and the stand then rests
    // (plants-flowering-vines 2026-10-03; Wrysk 2026-10-09 for the eaten-out crop): a
    // random time, exponential with mean `fruit_rest_s`, keyed by the stand and the tick,
    // so the bushes of a grove fruit out of step.
    let mut fell = (0.0, 0.0);
    if stand.crop.phase == CropPhase::Fruit {
        let cost = sc.fruit_cost.max(1.0);
        if stand.crop.to_make > 0.0 && (daylight > 0.0 || night_left.is_some()) && stand.profile_stage >= 1 {
            let rate = prod * if night_left.is_some() { sc.fruit_per_s * sc.night_bloom_scale } else { sc.fruit_per_s };
            let make = (rate * dt)
                .min(stand.crop.to_make)
                .min(stand.reserve.max(0.0) / cost)
                .min(night_left.unwrap_or(f64::INFINITY) / cost)
                .max(0.0);
            if make > 0.0 {
                stand.reserve -= cost * make;
                stand.fruit += make;
                book.made += make;
                stand.crop.to_make -= make;
                if stand.crop.to_make <= 1e-15 {
                    stand.crop.to_make = 0.0;
                }
                let overhead = (cost - 1.0) * make;
                if overhead > 0.0 {
                    book.respired(overhead);
                    book.heat(e_v * overhead);
                    book.overhead += overhead;
                }
                if let Some(left) = night_left.as_mut() {
                    *left = (*left - cost * make).max(0.0);
                    book.night[2] += cost * make;
                }
            }
        }
        stand.fruit_age_s += dt;
        let ended = if stand.fruit_age_s >= sc.fruit_drop_s {
            let o = std::mem::replace(&mut stand.fruit, 0.0);
            let m = (sc.fruit_mineral_fraction.max(0.0) * o).min(stand.mineral.max(0.0));
            stand.mineral -= m;
            // BLOOMCROWN-FRUIT: `fruit_fall_seed_share` of the fallen crop is its seed, sown
            // where it falls (the post-pass banks it); the rest is litter.
            let seed = sc.fruit_fall_seed_share.clamp(0.0, 1.0);
            let (so, sm) = (seed * o, seed * m);
            fell = (o - so, m - sm);
            book.sown = [so, sm];
            book.fell += o;
            true
        } else {
            !(stand.fruit > 0.0) && !(stand.crop.to_make > 0.0)
        };
        if ended {
            end_crop(stand, sc, draw_key);
        }
    }

    // The tissue built out of this tick's income settles its mineral: `n_tissue` per
    // unit, met from what arrived with the income first, the excess released to the
    // site's pool and a shortfall drawn from it. Only this stand draws on this site.
    let need = (sc.n_tissue * (dq_s + dp_a + dw + dq_r)).max(0.0);
    let settled = settle_mineral(arrived_mineral, need, g.mineral);
    stand.mineral += arrived_mineral - settled.released + settled.drawn;
    g.mineral += settled.released - settled.drawn;

    // ---- 4.5 senescence
    let shed = (sc.senescence * night * stand.foliage * dt).min(stand.foliage);
    book.shed = shed;
    let organic_before = stand.material();
    stand.foliage -= shed;
    // Senescence loses from the **top** foliage layer first: a plant drops its
    // canopy before its rosette, and the rosette persists
    // (`design/organism-anatomy-2026-09-21.md` §3, bloomcrown).
    {
        let n = sc.foliage_layer_count(stand.wood);
        crate::layers::shed_from_top(stand.layer_stocks_mut(n), shed);
        stand.settle_layers(n);
    }
    let shed_mineral = pull_mineral(stand, organic_before, shed);
    {
        let mut heat = FloraLedger::default();
        let (fo, fm) = fell;
        add_litter(config, g, shed + fo, shed_mineral + fm, e_v * (shed + fo), &mut heat);
        if heat.heat_out != 0.0 {
            book.heat(heat.heat_out);
        }
    }

    // ---- 4.6 dieback
    let die_back = stand.wood.min(sc.dieback * unpaid);
    let organic_before = stand.material();
    stand.wood -= die_back;
    let die_back_mineral = pull_mineral(stand, organic_before, die_back);
    if sc.trophic == Trophic::Saprotroph && sc.substrate_required {
        let mut heat = FloraLedger::default();
        add_litter(config, g, die_back, die_back_mineral, e_v * die_back, &mut heat);
        book.heat(heat.heat_out);
    } else {
        g.dead_wood += die_back;
        g.dead_wood_mineral += die_back_mineral;
        g.dead_wood_energy += e_v * die_back;
    }

    // ---- 4.6a the sun (GLOWCAP-2): a saprotroph whose exposure is above its shade dries —
    // its caps and its surface mycelium, each at its own rate times how far the exposure is
    // toward full sun ([`sun_share`]) times the daylight — to its own face's litter, with
    // their mineral and energy. Nothing at night, nothing in shade.
    let mut desiccated = false;
    if sc.trophic == Trophic::Saprotroph
        && (sc.sun_cap_loss_per_s > 0.0 || sc.sun_mycelium_loss_per_s > 0.0)
    {
        // Its own dark habitat shelters it in proportion (SUN-SHELTER).
        let shelter = (1.0 - sc.sun_dark_shelter.clamp(0.0, 1.0) * drink.darkness.clamp(0.0, 1.0)).max(0.0);
        let sun = sun_share(sc, l_eff) * daylight.max(0.0) * shelter;
        if sun > 0.0 {
            // GLOWCAP-3: a cap on wet ground keeps ([`SpeciesConfig::sun_cap_wet_shelter`]).
            let wet = (1.0 - sc.sun_cap_wet_shelter.clamp(0.0, 1.0) * mu.clamp(0.0, 1.0)).max(0.0);
            let cap = (sc.sun_cap_loss_per_s * sun * wet * dt).clamp(0.0, 1.0) * stand.foliage.max(0.0);
            // The exposed footprint persists as tissue retreats: drying draws against
            // its full mycelial capacity, capped by stock, rather than slowing to zero.
            let myc = (sc.sun_mycelium_loss_per_s * sun * dt * sc.wood_max).max(0.0).min(stand.wood.max(0.0));
            let wood_was = stand.wood;
            let organic_before = stand.material();
            stand.foliage -= cap;
            {
                let n = sc.foliage_layer_count(stand.wood);
                crate::layers::shed_from_top(stand.layer_stocks_mut(n), cap);
                stand.settle_layers(n);
            }
            stand.wood -= myc;
            let dried = cap + myc;
            let dried_mineral = pull_mineral(stand, organic_before, dried);
            let mut heat = FloraLedger::default();
            add_litter(config, g, dried, dried_mineral, e_v * dried, &mut heat);
            if heat.heat_out != 0.0 {
                book.heat(heat.heat_out);
            }
            book.sun = dried;
            desiccated = wood_was >= sc.alive_min && stand.wood < sc.alive_min;
        }
    }

    // ---- 4.6b the stage, after every change to the wood
    //
    // Growth and dieback both move `W`, and the profile is staged by `W / W_max`.
    // A stand that has crossed a threshold re-bins the tissue it **already holds**
    // into the new stage's layers, bottom-up: a seedling rosette that has grown a
    // stem does not conjure a crown, it lifts what it had. Nothing is created and
    // nothing is destroyed (decisions §4).
    stand.resync_layers(config.species(species));

    // ---- 4.7 death: the sun's when this tick's drying took it under, else starvation
    (stand.wood < sc.alive_min).then_some(if desiccated {
        DeathCause::Desiccated
    } else {
        DeathCause::Starved
    })
}

/// **The share of a full crop a flowering sets** (FLOWER-FRUIT): `floor + (1 − floor) ·
/// min(1, visits / visits_full)`, the floor clamped to `0..=1`; with `visits_full` not
/// positive any visit sets in full. `visits` is a count here and a mean in the web model.
pub fn pollinated_share(floor: f64, visits_full: f64, visits: f64) -> f64 {
    let floor = floor.clamp(0.0, 1.0);
    let v = visits.max(0.0);
    let got = if visits_full > 0.0 { (v / visits_full).min(1.0) } else if v > 0.0 { 1.0 } else { 0.0 };
    floor + (1.0 - floor) * got
}

/// **FRUIT-RAIN: the share of a full set a stand's roots let it set**: a ramp over its root
/// box's mean available water (0 at the wilting point, 1 at field capacity), nothing at or
/// below [`SpeciesConfig::fruit_dry_water`], all at or above
/// [`SpeciesConfig::fruit_wet_water`]. Both 0: always all.
pub(crate) fn fruit_water_share(sc: &SpeciesConfig, available: f64) -> f64 {
    ramp(available, sc.fruit_dry_water, sc.fruit_wet_water)
}

/// The crop sets at `size` organic (nothing made yet): the fruit phase, its clock at zero,
/// and the set booked.
fn set_crop(stand: &mut Stand, _sc: &SpeciesConfig, visited: bool, size: f64, book: &mut Booked) {
    stand.crop.phase = CropPhase::Fruit;
    stand.crop.flower_left_s = 0.0;
    stand.crop.to_make = size.max(0.0);
    stand.fruit_age_s = 0.0;
    book.crop_set = Some((visited, size.max(0.0)));
}

/// The crop is over (fallen or eaten out): idle, its clock at zero, and a rest drawn.
fn end_crop(stand: &mut Stand, sc: &SpeciesConfig, draw_key: u64) {
    stand.crop.phase = CropPhase::Idle;
    stand.crop.to_make = 0.0;
    stand.fruit_age_s = 0.0;
    if sc.fruit_rest_s > 0.0 {
        let u = 1.0 - Rng::keyed(DOMAIN_FRUIT_REST, draw_key, stand.id, 0).unit();
        stand.fruit_rest_s = -u.ln() * sc.fruit_rest_s;
    }
}

/// How far a saprotroph's `exposure` ([`Stand::light`]) is from shade toward full sun, for
/// its sun loss ([`SpeciesConfig::sun_shade_max`]): 0 at and below `sun_shade_max`, rising
/// linearly to 1 at full sun.
pub(crate) fn sun_share(sc: &SpeciesConfig, exposure: f64) -> f64 {
    if !(exposure > sc.sun_shade_max) || sc.sun_shade_max >= 1.0 {
        return 0.0;
    }
    ramp(exposure, sc.sun_shade_max, 1.0)
}

/// **A stand cures**: `cure_shed` of its foliage falls to its site's litter, from the top
/// layer down like senescence, with its share of the stand's mineral and its energy —
/// booked as shed foliage — and it is marked cured with its dormancy clock at zero.
fn cure(config: &FloraConfig, stand: &mut Stand, g: &mut Ground, book: &mut Booked) {
    let sc = config.species(stand.species);
    let e_v = sc.energy_density;
    let shed = (sc.cure_shed.clamp(0.0, 1.0) * stand.foliage).max(0.0);
    let before = stand.material();
    stand.foliage -= shed;
    let n = sc.foliage_layer_count(stand.wood);
    crate::layers::shed_from_top(stand.layer_stocks_mut(n), shed);
    stand.settle_layers(n);
    let mineral = pull_mineral(stand, before, shed);
    let mut heat = FloraLedger::default();
    add_litter(config, g, shed, mineral, e_v * shed, &mut heat);
    if heat.heat_out != 0.0 {
        book.heat(heat.heat_out);
    }
    book.shed = shed;
    book.cure_shed = shed;
    book.cured = true;
    stand.cured = true;
    stand.dry_s = 0.0;
}

/// **One dormant tick** of a cured stand: no income at all — no photosynthesis, no
/// growth, no senescence, no reflush — and `cure_upkeep` of its maintenance (`scale` the
/// temperature and night factors) paid from its reserve; maintenance it cannot pay
/// diebacks its wood as usual. Its dormancy clock runs, and past `cure_max_s` the drought
/// kills it, as it does when its reserve and wood run out.
fn dormant(
    config: &FloraConfig,
    stand: &mut Stand,
    g: &mut Ground,
    scale: f64,
    book: &mut Booked,
    dt: f64,
) -> Option<DeathCause> {
    let sc = config.species(stand.species);
    let e_v = sc.energy_density;
    let m = (sc.maintenance * scale * sc.cure_upkeep * stand.wood * dt).max(0.0);
    let mut budget = Budget::new(0.0, 0.0);
    let unpaid = budget.upkeep(&mut stand.reserve, m).unpaid;
    let respired = budget.close();
    book.respired(respired);
    book.heat(e_v * respired);
    let die_back = stand.wood.min(sc.dieback * unpaid);
    let before = stand.material();
    stand.wood -= die_back;
    let die_back_mineral = pull_mineral(stand, before, die_back);
    g.dead_wood += die_back;
    g.dead_wood_mineral += die_back_mineral;
    g.dead_wood_energy += e_v * die_back;
    stand.resync_layers(sc);
    stand.dry_s += dt;
    // A dormant stand whose reserve and crown run out has died of the drought it slept
    // through, as one past `cure_max_s` has.
    if stand.wood < sc.alive_min {
        Some(DeathCause::Drought)
    } else if sc.cure_max_s > 0.0 && stand.dry_s >= sc.cure_max_s {
        Some(DeathCause::Drought)
    } else {
        None
    }
}

/// The mineral belonging to `moved` units of a stand's organic matter, taken out of the
/// stand's mineral stock. Proportional: a stand's mineral is a stock and not
/// `n_tissue · O`, because respiration leaves mineral behind, so a transfer of a
/// fraction of the organic matter has to take the same fraction of the mineral.
/// `before` is the stand's organic matter *including* `moved`.
///
/// `pub(crate)` because a **withdrawal** out of a stand's foliage is the same transfer
/// ([`crate::Flora::take_foliage`]): a consumer taking a fifth of a stand's material takes
/// a fifth of its mineral, exactly as senescence and a leaving propagule package do. One
/// rule, one function.
pub(crate) fn pull_mineral(stand: &mut Stand, before: f64, moved: f64) -> f64 {
    if moved <= 0.0 || before <= 0.0 || stand.mineral <= 0.0 {
        return 0.0;
    }
    let out = if moved >= before {
        stand.mineral
    } else {
        cubarium_voxel::pro_rata(stand.mineral, moved, before)
    };
    stand.mineral -= out;
    out
}

/// §4.7 death: wood to dead wood, foliage, reserve and any saved parcel to litter under the
/// energy cap,
/// and the stand's mineral split between the two in proportion to the organic matter
/// each takes.
///
/// The one death path, whatever killed the stand. For a species with
/// [`crate::SpeciesConfig::falls`] (the vaulttree) the wood, its mineral and
/// its energy are laid in equal shares along its [`fall_line`] instead of on its own site;
/// the litter stays where the stand stood. Every other species' line is its own site.
pub(crate) fn die(
    config: &FloraConfig,
    view: &VoxelView<'_>,
    stand: &Stand,
    ground: &mut Vec<Ground>,
    ledger: &mut FloraLedger,
    cause: DeathCause,
    log: &mut Vec<DeathRecord>,
) {
    let sc = config.species(stand.species);
    let e_v = sc.energy_density;
    let organic = stand.material();
    if sc.trophic == Trophic::Saprotroph && sc.substrate_required {
        let gi = ground_slot(ground, stand.site);
        add_litter(config, &mut ground[gi], organic, stand.mineral, e_v * organic, ledger);
        ledger.deaths += 1;
        ledger.deaths_by_cause[cause.index()][stand.species.index()] += 1;
        log.push(DeathRecord { id: stand.id, site: stand.site, species: stand.species, cause });
        return;
    }
    let wood_mineral = cubarium_voxel::pro_rata(stand.mineral, stand.wood, organic);
    let wood_energy = e_v * stand.wood;
    let line = if sc.falls {
        fall_line(config, view, stand)
    } else {
        vec![(stand.site, 1)]
    };
    let n: usize = line.iter().map(|l| l.1).sum();
    let (mut wood_left, mut mineral_left, mut energy_left) =
        (stand.wood, wood_mineral, wood_energy);
    for (i, &(site, parts)) in line.iter().enumerate() {
        // Equal shares, and the last destination takes exactly what is left, so the
        // line's total is the wood at death to the last bit.
        let (w, m, e) = if i + 1 == line.len() {
            (wood_left, mineral_left, energy_left)
        } else {
            let f = parts as f64 / n as f64;
            (stand.wood * f, wood_mineral * f, wood_energy * f)
        };
        wood_left -= w;
        mineral_left -= m;
        energy_left -= e;
        let gi = if site == stand.site {
            ground_slot(ground, site)
        } else {
            provisioned_slot(config, ground, site, ledger)
        };
        let g = &mut ground[gi];
        g.dead_wood += w;
        g.dead_wood_mineral += m;
        g.dead_wood_energy += e;
    }
    // A parcel dies with its donor: material saved for a package that will never be sent
    // falls where the foliage and the reserve fall, and its mineral goes with it.
    let shed = stand.foliage + stand.reserve + stand.parcel + stand.nectar + stand.fruit;
    let shed_mineral = (stand.mineral - wood_mineral).max(0.0);
    let gi = ground_slot(ground, stand.site);
    add_litter_cap(
        config.litter_energy_cap,
        &mut ground[gi],
        shed,
        shed_mineral,
        e_v * shed,
        ledger,
    );
    ledger.deaths += 1;
    ledger.deaths_by_cause[cause.index()][stand.species.index()] += 1;
    if stand.place == crate::FaceLayer::Under {
        ledger.under_deaths[cause.index()][stand.species.index()] += 1;
    }
    log.push(DeathRecord {
        id: stand.id,
        site: stand.site,
        species: stand.species,
        cause,
    });
}

/// **The fall**: where a falling stand's wood lands, as
/// `(site, shares)` with the shares summing to `round(crown_radius / voxel)`, at least
/// one.
///
/// The line runs from the stand's own site in a direction hashed from the world seed and
/// the site alone — not the terrain, not the tick — one site per step along the major
/// axis of that direction (the minor axis rounded), so share `k` lies `k` sites out. The
/// site in a column is its highest support face no higher than the crown's top; a column
/// with none there is **unsupported**, and its share goes to the nearest supported site on
/// the line (the nearer the origin on a tie), which the origin always is.
///
/// Public so a diagnostic can say where a stand that died would have fallen; `die` is the
/// only caller in the model.
pub fn fall_line(config: &FloraConfig, view: &VoxelView<'_>, stand: &Stand) -> Vec<(Site, usize)> {
    let sc = config.species(stand.species);
    let c = view.config;
    let voxel_m = c.voxel_m;
    let n = ((sc.crown_radius_m_at(stand.wood) / voxel_m).round().max(1.0)) as usize;
    let origin = stand.site;
    let index = c.index(i64::from(origin.x), origin.y, origin.z) as u64;
    let mut rng = Rng::keyed(DOMAIN_FALL, c.seed, index, 0);
    let angle = (rng.next_u64() >> 11) as f64 / (1u64 << 53) as f64 * std::f64::consts::TAU;
    let (dx, dz) = (angle.cos(), angle.sin());
    let major = dx.abs().max(dz.abs());
    let (sx, sz) = (dx / major, dz / major);
    let top = origin.y.saturating_add(sc.crown_voxels(stand.wood, voxel_m));
    let width = i64::from(c.width);

    // Each share's own site, or `None` where the column holds no support under the crown.
    let own: Vec<Option<Site>> = (0..n)
        .map(|k| {
            if k == 0 {
                return Some(origin);
            }
            let x = (i64::from(origin.x) + (k as f64 * sx).round() as i64).rem_euclid(width);
            let z = i64::from(origin.z) + (k as f64 * sz).round() as i64;
            let z = c.wrap().z(z)?;
            (0..=top.min(c.height.saturating_sub(1)))
                .rev()
                .find(|&y| view.is_support(x, y, z))
                .map(|y| Site { x: x as u32, y, z })
        })
        .collect();
    let mut out: Vec<(Site, usize)> = Vec::new();
    for k in 0..n {
        let site = match own[k] {
            Some(s) => s,
            None => (1..n)
                .flat_map(|d| [k.checked_sub(d), Some(k + d)])
                .flatten()
                .find_map(|j| own.get(j).copied().flatten())
                .unwrap_or(origin),
        };
        match out.iter_mut().find(|e| e.0 == site) {
            Some(e) => e.1 += 1,
            None => out.push((site, 1)),
        }
    }
    out
}

/// The site's ground entry, **provisioned** if the site has none: a fallen log is a
/// landing like a package or a deposit, so an unrepresented site gets its
/// `initial_mineral`, booked as `seeded_mineral_in` ([`crate::Provision::Lazy`]).
pub(crate) fn provisioned_slot(
    config: &FloraConfig,
    ground: &mut Vec<Ground>,
    site: Site,
    ledger: &mut FloraLedger,
) -> usize {
    let at = ground.binary_search_by_key(&site, |g| g.site);
    provisioned_slot_at(config, ground, site, at, ledger)
}

/// PAR-FINISH: `site`'s binary search of the ground now, from `at`, its search of the
/// ground before the entries at `added` (ascending, none of them there before) were
/// inserted: the entries below it moved it up by one each, and it is found if it is one of
/// them.
pub(crate) fn searched_since(at: Result<usize, usize>, site: Site, added: &[Site]) -> Result<usize, usize> {
    let below = added.partition_point(|&a| a < site);
    match at {
        Ok(i) => Ok(i + below),
        Err(i) if added.get(below) == Some(&site) => Ok(i + below),
        Err(i) => Err(i + below),
    }
}

/// PAR-FINISH: note in `added` (ascending) an entry [`provisioned_slot_at`] inserted.
pub(crate) fn note_added(added: &mut Vec<Site>, at: Result<usize, usize>, site: Site) {
    if at.is_err() {
        let i = added.partition_point(|&a| a < site);
        added.insert(i, site);
    }
}

/// [`provisioned_slot`] where `at` is already `site`'s binary search of `ground`.
pub(crate) fn provisioned_slot_at(
    config: &FloraConfig,
    ground: &mut Vec<Ground>,
    site: Site,
    at: Result<usize, usize>,
    ledger: &mut FloraLedger,
) -> usize {
    debug_assert_eq!(at, ground.binary_search_by_key(&site, |g| g.site));
    crate::spread::ground_mark(site);
    match at {
        Ok(i) => i,
        Err(i) => {
            ledger.seeded_mineral_in += config.initial_mineral;
            ground.insert(i, Ground::new(site, config.initial_mineral));
            i
        }
    }
}

fn add_litter(
    config: &FloraConfig,
    g: &mut Ground,
    organic: f64,
    mineral: f64,
    energy: f64,
    ledger: &mut FloraLedger,
) {
    add_litter_cap(
        config.litter_energy_cap,
        g,
        organic,
        mineral,
        energy,
        ledger,
    );
}

/// Litter takes the organic matter, the mineral that was in it, and as much of its energy
/// as `e_d_max · D` leaves room for; the rest of the energy is respired. The mineral is
/// never capped: it has nowhere else to be.
///
/// `pub(crate)` because a **litter deposit** ([`crate::Flora::deposit`]) is the same
/// transfer into the same pool under the same cap: one rule, one function.
pub(crate) fn add_litter_cap(
    cap: f64,
    g: &mut Ground,
    organic: f64,
    mineral: f64,
    energy: f64,
    ledger: &mut FloraLedger,
) {
    if organic <= 0.0 && energy <= 0.0 && mineral <= 0.0 {
        return;
    }
    crate::spread::ground_mark(g.site);
    g.litter += organic;
    g.litter_mineral += mineral;
    let room = (cap * g.litter - g.litter_energy).max(0.0);
    let kept = energy.min(room).max(0.0);
    g.litter_energy += kept;
    ledger.heat_out += energy - kept;
}

/// The site's ground entry, created empty if a stand somehow has none. Empty is the
/// only safe creation here: `initial_mineral` is a named inflow, and mineral that is not
/// booked is a residual.
fn ground_slot(ground: &mut Vec<Ground>, site: Site) -> usize {
    crate::spread::ground_mark(site);
    match ground.binary_search_by_key(&site, |g| g.site) {
        Ok(i) => i,
        Err(i) => {
            ground.insert(i, Ground::new(site, 0.0));
            i
        }
    }
}

// ------------------------------------------------------------ 7. decomposition

/// Litter and dead wood decompose at their own rates, drawing on what the site held
/// **before** this tick: organic matter this tick deposited is eligible from the next
/// one. Decomposition respires the organic matter out of the system (`respired_out`) and
/// releases the stock's mineral to the site's pool **at the same fraction**, so mineral
/// is conserved exactly and a decomposing stock's mineral density never moves. Energy
/// leaves at the stock's current density for the same reason, which is what lets the
/// `e_d_max` cap survive without a re-clamp.
/// The dead pools' tick alone: the tick-start snapshot and [`decompose`], exactly as
/// [`step`] runs them, and nothing else — no clock, no growth, no litterfall. For a frozen
/// episode that replays a world's production and must still let its dead pools rot at
/// the model's own rates.
pub(crate) fn decompose_only(flora: &mut Flora) {
    let pre: Vec<Pre> = flora
        .ground
        .iter()
        .map(|g| Pre {
            site: g.site,
            litter: g.litter,
            dead_wood: g.dead_wood,
            carrion: g.carrion,
        })
        .collect();
    decompose(flora, &pre, DT, &Active::all(), 1);
}

/// The ledger's sums one ground entry's decomposition adds to, in the order it adds them.
#[derive(Default)]
struct Decomposed {
    /// `(heat out, respired)` of each pool that lost anything: litter, dead wood, carrion.
    gone: [Option<(f64, f64)>; 3],
    pools: usize,
    /// What each pool lost (`decomposed_by_pool`).
    by_pool: [f64; 3],
}

impl Decomposed {
    fn gone(&mut self, gone: (f64, f64)) {
        self.gone[self.pools] = Some(gone);
        self.pools += 1;
    }

    /// Onto the ledger, as the one loop booked an entry: each sum takes its terms in order.
    fn book(&self, ledger: &mut FloraLedger) {
        for (out, dec) in self.gone.iter().flatten() {
            ledger.heat_out += out;
            ledger.respired_out += dec;
        }
        for (sum, lost) in ledger.decomposed_by_pool.iter_mut().zip(self.by_pool) {
            *sum += lost;
        }
    }
}

/// **One ground entry's decomposition**, off the stocks `pre` it held when the tick began:
/// it writes the entry alone and returns what the ledger is owed.
fn decompose_entry(config: &FloraConfig, g: &mut Ground, pre: &Pre, dt: f64) -> Decomposed {
    let mut book = Decomposed::default();
    let (pre, i) = (std::slice::from_ref(pre), 0);
    let fragmentation = if config.litter_fragment_duration_s > 0.0 {
        (g.fragmented_s / config.litter_fragment_duration_s).clamp(0.0, 1.0)
    } else { 0.0 };
    g.fragmented_s = (g.fragmented_s - dt).max(0.0);
    let (litter0, wood0, carrion0) = (pre[i].litter, pre[i].dead_wood, pre[i].carrion);
    let before = g.litter;
    if let Some(gone) = decompose_pool(
        &mut g.litter,
        &mut g.litter_mineral,
        &mut g.litter_energy,
        &mut g.mineral,
        config.decomposition * (1.0 + config.litter_fragment_boost * fragmentation),
        dt,
        litter0,
    ) {
        book.gone(gone);
    }
    book.by_pool[0] = before - g.litter;
    let before = g.dead_wood;
    if let Some(gone) = decompose_pool(
        &mut g.dead_wood,
        &mut g.dead_wood_mineral,
        &mut g.dead_wood_energy,
        &mut g.mineral,
        config.wood_decomposition,
        dt,
        wood0,
    ) {
        book.gone(gone);
    }
    book.by_pool[1] = before - g.dead_wood;
    let before = g.carrion;
    // Carrion, at its own rate, on exactly the two flows the other two pools use: a
    // corpse is not a special case of the ledger, only of the clock.
    if let Some(gone) = decompose_pool(
        &mut g.carrion,
        &mut g.carrion_mineral,
        &mut g.carrion_energy,
        &mut g.mineral,
        config.carrion_decomposition,
        dt,
        carrion0,
    ) {
        book.gone(gone);
    }
    book.by_pool[2] = before - g.carrion;
    book
}

/// The fewest ground entries a worker decomposes (an entry is some tens of nanoseconds).
const GROUND_CHUNK: usize = 2048;

fn decompose(flora: &mut Flora, pre: &[Pre], dt: f64, act: &Active, threads: usize) {
    let Flora {
        config,
        ground,
        ledger,
        ..
    } = flora;
    // Both lists are in site order. The merge below skips new sites (no
    // eligible stocks) and sites pruned since prep.
    cubarium_voxel::voxel_seq!(spots, "decompose.members");
    let mine = flora.ground_slices.members(act, ground);
    cubarium_voxel::voxel_seq_next!(spots, "decompose.entries");
    // PLANT-THREADS: an entry's decomposition reads its own tick-start stocks and writes
    // itself alone (`decompose_entry`), so the entries go to the threads in runs of the
    // ground list, each worker holding its own run of it; what the ledger is owed comes
    // back in entry order and is booked on this thread, each sum term by term as before.
    let chunks = if serial_reference() { 1 } else { chunk_count_floor(mine.len(), threads, GROUND_CHUNK) };
    if chunks <= 1 {
        let mut i = 0;
        for gi in mine {
            let g = &mut ground[gi as usize];
            while i < pre.len() && pre[i].site < g.site {
                i += 1;
            }
            // A site the tick created has nothing eligible yet.
            if i == pre.len() || pre[i].site != g.site {
                continue;
            }
            decompose_entry(config, g, &pre[i], dt).book(ledger);
        }
        return;
    }
    // The ground list cut where the chunks of `mine` end: `for_chunks_floor`'s own ranges.
    let per = mine.len().div_ceil(chunks);
    let mut runs: Vec<(&mut [Ground], usize)> = Vec::with_capacity(chunks);
    let (mut rest, mut base) = (&mut ground[..], 0usize);
    for k in 0..chunks {
        let part = &mine[(k * per).min(mine.len())..((k + 1) * per).min(mine.len())];
        let (lo, hi) = match (part.first(), part.last()) {
            (Some(&lo), Some(&hi)) => (lo as usize, hi as usize + 1),
            _ => (base, base),
        };
        let (run, tail) = std::mem::take(&mut rest).split_at_mut(lo - base).1.split_at_mut(hi - lo);
        runs.push((run, lo));
        rest = tail;
        base = hi;
    }
    let (config, mine) = (&*config, &mine);
    let owed = for_chunks_floor(mine.len(), threads, GROUND_CHUNK, &mut runs, || unreachable!("a run a chunk"), |range, (run, from)| {
        cubarium_voxel::voxel_spot!("decompose.entries.workers", {
            let mut owed: Vec<Decomposed> = Vec::with_capacity(range.len());
            let mut i = mine[range.clone()].first().map_or(0, |&gi| pre.partition_point(|p| p.site < run[gi as usize - *from].site));
            for &gi in &mine[range] {
                let g = &mut run[gi as usize - *from];
                while i < pre.len() && pre[i].site < g.site {
                    i += 1;
                }
                if i == pre.len() || pre[i].site != g.site {
                    continue;
                }
                owed.push(decompose_entry(config, g, &pre[i], dt));
            }
            owed
        })
    });
    for entry in owed.iter().flatten() {
        entry.book(ledger);
    }
}

/// What one site held when this tick started: the stocks [`decompose`] may draw on.
struct Pre {
    site: Site,
    litter: f64,
    dead_wood: f64,
    carrion: f64,
}

/// One dead pool's tick of decomposition: `rate · dt` of the **tick-start** stock `stock0`,
/// capped by what the pool holds now, respired out of the system, with the mineral released
/// into `pool` and the energy leaving as heat **both at the stock's current density** — so
/// neither density moves, mineral is conserved exactly, and litter's `e_d_max` cap needs no
/// re-clamp. Never `0/0`: the guard is the `min` above the division.
fn decompose_pool(
    organic: &mut f64,
    mineral: &mut f64,
    energy: &mut f64,
    pool: &mut f64,
    rate: f64,
    dt: f64,
    stock0: f64,
) -> Option<(f64, f64)> {
    let dec = (rate * dt * stock0).min(*organic).max(0.0);
    if !(dec > 0.0) || !(*organic > 0.0) {
        return None;
    }
    let f = dec / *organic;
    let out = *energy * f;
    *energy -= out;
    let released = (*mineral * f).min(*mineral);
    *mineral -= released;
    *pool += released;
    *organic -= dec;
    Some((out, dec))
}

// ------------------------------------------------------ 8–9. seed bank, propagules

// `seeds.rs`: the bank's checks, germination, attrition and every dispersal mode.

/// The germination predicate for every **birth a tick makes** — the bank's lottery and a
/// runner's daughter: wet enough for its roots, **aerated** enough for them (the site's
/// saturated fraction *now*, so an intolerant species is shut out of a waterlogged basin
/// rather than merely doing badly there), bright enough for its leaves, something to eat
/// if it eats wood, and not already under water it cannot stand in.
///
/// It also reads the clock: a photosynthetic newborn waits for `daylight` above zero,
/// because one that comes up in the dark has no income until dawn and a reserve sized for
/// minutes. The public habitat predicates ([`establishment_gates`] and its forms) are about
/// the site, not the hour: a host founding a world at night still finds its habitat.
///
/// A site that passes every gate is then asked the **canopy gate**
/// ([`SpeciesConfig::establish_light_margin`]): whether the light that reaches the
/// species' newborn through the taller foliage around it pays the newborn's upkeep
/// ([`canopy_pays`]). The answer says which of the two refused.
#[allow(clippy::too_many_arguments)]
pub(crate) fn establishes(
    view: &VoxelView<'_>,
    sky: &mut Vec<(Site, f64)>,
    ground: &[Ground],
    stands: &StandStore,
    config: &FloraConfig,
    site: Site,
    species: Species,
    daylight: f64,
) -> Establish {
    establishes_with(view, sky, ground, stands, config, site, species, daylight, None)
}

/// [`establishes`], reading the shaders through the step's column index when there is one
/// ([`crate::columns`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn establishes_with(
    view: &VoxelView<'_>,
    sky: &mut Vec<(Site, f64)>,
    ground: &[Ground],
    stands: &StandStore,
    config: &FloraConfig,
    site: Site,
    species: Species,
    daylight: f64,
    cols: Option<&crate::columns::StandColumns>,
) -> Establish {
    let sc = config.species(species);
    if sc.trophic == Trophic::Photo && daylight <= 0.0 {
        return Establish::Gates;
    }
    let visibility = sky_at(sky, view, site);
    let (dead_wood, litter) = substrate_pools_in_box(view, ground, site, sc);
    let g = establishment_gates_with_sky(view, site, sc, visibility, dead_wood, litter);
    if !g.passes() {
        return Establish::Gates;
    }
    if !canopy_pays(config, view, ground, stands, site, species, visibility, &g, cols) {
        return Establish::Canopy;
    }
    Establish::Yes
}

/// [`establishes`]'s answer: refused by the site's gates, refused by the canopy gate, or
/// a newborn may come up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Establish {
    Gates,
    Canopy,
    Yes,
}


/// The mineral Monod factor of §4.1's income, `N / (N + K_N)`, on a site pool `n`.
pub(crate) fn monod(sc: &SpeciesConfig, n: f64) -> f64 {
    if n + sc.nutrient_half > 0.0 {
        n / (n + sc.nutrient_half)
    } else {
        0.0
    }
}

/// **A photosynthetic stand's carbon break-even, as a cover ratio**: its income at full
/// daylight over its upkeep,
///
/// `assimilation · L_eff · P · μ · monod / (maintenance · W + (1 + c_g) · senescence · P)`,
///
/// where the upkeep is maintenance plus the construction cost of replacing the foliage it
/// sheds — the break-even [`SpeciesConfig::velvetpad`]'s doc states for a full-foliage
/// stand, here at the stand's own `W` and `P`. Read at the reference temperature, with no
/// aeration stress (a newborn has none) and the night out of it: a statement about the
/// stand's light, moisture and mineral, not about the hour. One or more pays. Infinity for
/// a saprotroph, which is not judged on light, and for a stand with no upkeep.
pub fn break_even_cover(
    sc: &SpeciesConfig,
    wood: f64,
    foliage: f64,
    l_eff: f64,
    moisture: f64,
    monod: f64,
) -> f64 {
    if sc.trophic != Trophic::Photo {
        return f64::INFINITY;
    }
    let upkeep = sc.maintenance * wood.max(0.0) + (1.0 + sc.build) * sc.senescence * foliage.max(0.0);
    let income = sc.assimilation * l_eff * foliage.max(0.0) * moisture * monod;
    if upkeep <= 0.0 {
        return f64::INFINITY;
    }
    (income / upkeep).max(0.0)
}

/// What a curing species' dry clock reads on one tick (package DORMANCY): the root box's
/// mean available water and the stand's moisture `μ` (its ramp of it), its light response,
/// aeration stress, its site's mineral, and its wood and foliage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CureRead {
    pub available: f64,
    pub moisture: f64,
    pub light_eff: f64,
    pub stress: f64,
    pub mineral: f64,
    pub wood: f64,
    pub foliage: f64,
}

/// **Is the stand short on its water?** ([`SpeciesConfig::cure_cover`]): `Some(true)` when
/// the income its water lets it earn, after the reserve's share, covers less than
/// `cure_cover` of its upkeep and leaf turnover while full water would cover it;
/// `Some(false)` when it covers it (or the knob is off); `None` when even full water would
/// not — water is not the question (no light, too little mineral).
pub fn water_short(sc: &SpeciesConfig, r: &CureRead) -> Option<bool> {
    if !(sc.cure_cover > 0.0) {
        return Some(false);
    }
    let usable = (1.0 - sc.reserve_share).max(0.0);
    let n = monod(sc, r.mineral);
    let wet = (1.0 - r.stress).clamp(0.0, 1.0);
    let at = |mu: f64| usable * break_even_cover(sc, r.wood, r.foliage, r.light_eff, mu * wet, n);
    if at(1.0) < sc.cure_cover {
        return None;
    }
    Some(at(r.moisture) < sc.cure_cover)
}

/// Optional study stream, emitted only at actual stand transitions and before shedding.
fn trace_cure(clause: &str, stand: &Stand, r: &CureRead, climate: Climate) {
    static ENABLED: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var_os("CUBARIUM_TRACE_CURES").is_some());
    if *ENABLED {
        let Site { x, y, z } = stand.site;
        eprintln!("transition,{clause},{},{},{x},{y},{z},{},{},{},{},{},{},{},{},{},{}",
            stand.species.name(), stand.id, r.available, r.moisture, r.light_eff, r.mineral,
            r.stress, r.wood, r.foliage, stand.dry_s, climate.daylight, climate.night);
    }
}

/// What the curing clock does to a stand this tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CureStep {
    /// Green, growing by the ordinary rules (its clock ran, held or reset).
    Green,
    /// Green, and its clock reached `cure_after_s`: it cures now.
    Cure,
    /// Cured, and stays dormant this tick.
    Dormant,
    /// Cured, and its water reached `cure_resume_water`: it wakes now.
    Wake,
}

/// **The curing clock** of a curing species ([`SpeciesConfig::cure_after_s`] positive): a
/// cured stand wakes at `cure_resume_water`; a green one's `dry_s` runs while its root box
/// is below `cure_water`, or below `cure_resume_water` and [`water_short`]; holds while
/// below `cure_resume_water` and water is not the question; and resets otherwise. One rule,
/// read by the plant step and by the webmodel's stand law.
pub fn cure_step(sc: &SpeciesConfig, cured: bool, dry_s: &mut f64, r: &CureRead, dt: f64) -> CureStep {
    if cured {
        if r.available >= sc.cure_resume_water {
            *dry_s = 0.0;
            return CureStep::Wake;
        }
        return CureStep::Dormant;
    }
    let dry = if r.available < sc.cure_water {
        Some(true)
    } else if r.available < sc.cure_resume_water {
        water_short(sc, r)
    } else {
        Some(false)
    };
    match dry {
        Some(true) => {
            *dry_s += dt;
            if *dry_s >= sc.cure_after_s {
                return CureStep::Cure;
            }
        }
        Some(false) => *dry_s = 0.0,
        None => {}
    }
    CureStep::Green
}

/// **The rootstock's clock** ([`SpeciesConfig::rootstock_after_s`] positive), the curing
/// clock on the water band: a dormant stand wakes the tick its water is back in its band
/// ([`in_water_band`]); a green one's `dry_s` runs while it is out of the band and resets
/// in it, and at `rootstock_after_s` its shoots die back.
pub fn rootstock_step(sc: &SpeciesConfig, cured: bool, dry_s: &mut f64, out_of_band: bool, dt: f64) -> CureStep {
    if cured {
        if !out_of_band {
            *dry_s = 0.0;
            return CureStep::Wake;
        }
        return CureStep::Dormant;
    }
    if out_of_band {
        *dry_s += dt;
        if *dry_s >= sc.rootstock_after_s {
            return CureStep::Cure;
        }
    } else {
        *dry_s = 0.0;
    }
    CureStep::Green
}

/// **The canopy gate** ([`SpeciesConfig::establish_light_margin`]): whether a newborn of
/// `species` on `site` — the stand one package builds ([`crate::seeds::newborn_stand`]) —
/// would earn at least the margin times its upkeep under the light reaching it through
/// every other stand's taller foliage ([`canopy_light`]), at the site's moisture (`gates`'
/// root-box reading through the species' ramp) and the site's mineral. `visibility` is
/// the site's terrain sky, as the gates read it. Always true for a saprotroph and for a
/// margin of zero.
#[allow(clippy::too_many_arguments)]
pub(crate) fn canopy_pays(
    config: &FloraConfig,
    view: &VoxelView<'_>,
    ground: &[Ground],
    stands: &StandStore,
    site: Site,
    species: Species,
    visibility: f64,
    gates: &Gates,
    cols: Option<&crate::columns::StandColumns>,
) -> bool {
    let sc = config.species(species);
    if sc.trophic != Trophic::Photo || !(sc.establish_light_margin > 0.0) {
        return true;
    }
    let newborn = crate::seeds::newborn_stand(config, site, species);
    let l_eff = canopy_light_with(config, stands, view, visibility, &newborn, cols);
    let mu = gates.mean_water.map_or(0.0, |m| sc.moisture_at(m));
    let n = match ground.binary_search_by_key(&site, |g| g.site) {
        Ok(gi) => ground[gi].mineral,
        Err(_) => config.initial_mineral,
    };
    let prod = config.productivity_scale.max(0.0);
    if prod * break_even_cover(sc, newborn.wood, newborn.foliage, l_eff, mu, monod(sc, n)) < sc.establish_light_margin {
        return false;
    }
    if !config.establish_grown {
        return true;
    }
    // **Can it grow up?** (the light rule, Wrysk 2026-12-14): the plant grown to its
    // species' full size on this face, its crown full, in the light the crowns over that
    // size leave it (the same band law as any stand: a crown below its layers shades
    // nothing, one level with them half), and in the room the upright crowns that hold as
    // much wood and reach any column of its grown crown leave it ([`crate::room`]; it is the
    // newest stand, so it loses every tie). Its income is that of `alpha · wood_max · room`
    // leaves; its wood's upkeep is whole.
    let mut grown = newborn;
    grown.wood = sc.wood_max;
    grown.foliage = sc.alpha * sc.wood_max;
    grown.bin_foliage(sc, config.voxel_m);
    let l_grown = canopy_light_with(config, stands, view, visibility, &grown, cols);
    let room = if config.crown_room && crate::room::takes_room(config, &grown) {
        let (wrap, voxel_m) = (view.config.wrap(), view.config.voxel_m);
        let mut rivals = Vec::new();
        crate::room::grown_rivals(config, stands, wrap, voxel_m, &grown, &mut rivals);
        crate::room::room_among(config, wrap, voxel_m, &grown, &rivals)
    } else {
        1.0
    };
    prod * break_even_cover(sc, grown.wood, grown.foliage * room, l_grown, mu, monod(sc, n)) >= sc.establish_light_margin
}

/// The farthest any stand's foliage can reach sideways, in whole cells of `voxel_m`: the
/// widest crown radius any species reaches at any size, times its widest layer.
pub(crate) fn shade_reach(config: &FloraConfig, voxel_m: f64) -> i64 {
    species_shade_reach(config, voxel_m).into_iter().max().unwrap_or(1)
}

/// [`shade_reach`] species by species, by [`Species::index`]: the farthest, in whole cells
/// along `x` or `z`, that any foliage layer of a stand of that species reaches sideways at
/// any size. A layer's disc radius is its profile `radius` times the stand's crown radius
/// ([`crate::layer_iter`]), and the crown radius never exceeds the larger end of
/// `crown_radius_m`, so a stand farther than this from a column along either axis shades
/// nothing in it.
pub(crate) fn species_shade_reach(config: &FloraConfig, voxel_m: f64) -> [i64; Species::COUNT] {
    Species::ALL.map(|sp| {
        let sc = config.species(sp);
        let layer = sc
            .profile
            .iter()
            .flat_map(|p| p.layers.iter())
            .filter(|l| l.kind.bears_foliage())
            .map(|l| l.radius)
            .fold(0.0f64, f64::max);
        let r = sc.crown_radius_m[0].max(sc.crown_radius_m[1]).max(0.0) / voxel_m;
        ((r * layer).ceil() as i64).saturating_add(1)
    })
}

/// **The light a stand would earn on its site now**, `L_eff`: [`light_per_stand`]'s sweep
/// for one receiver that is not (yet) in `stands` — the open sky over its site times what
/// every foliage layer of another site's stand whose top is strictly above each of its
/// layers and whose footprint holds its column lets through, averaged over its layers by
/// their stock, through the species' light response. A stand on its own site (the cover
/// a seedling comes up through, the glowcap under a plant) shades it not at all.
///
/// The stands are `(site, place)`-sorted, so the shaders are the runs of the columns
/// within [`shade_reach`] in `x`, filtered in `z`.
pub(crate) fn canopy_light(
    config: &FloraConfig,
    stands: &StandStore,
    view: &VoxelView<'_>,
    open: f64,
    receiver: &Stand,
) -> f64 {
    canopy_light_with(config, stands, view, open, receiver, None)
}

/// [`canopy_light`], with each x-slab's stands in the window's rows read through the column
/// index when enabled: the same stands in the same order, so the
/// same sum.
pub(crate) fn canopy_light_with(
    config: &FloraConfig,
    stands: &StandStore,
    view: &VoxelView<'_>,
    open: f64,
    receiver: &Stand,
    cols: Option<&crate::columns::StandColumns>,
) -> f64 {
    let voxel_m = view.config.voxel_m;
    let width = view.config.width;
    let wrap = view.config.wrap();
    let z_period = wrap.metres(1.0).z_m;
    let mut mine: Vec<Shade> = Vec::with_capacity(4);
    shade_layers_into(config, receiver, voxel_m, &mut mine);
    // Optical depth over each of the receiver's layers, summed.
    let mut over: Vec<f64> = vec![0.0; mine.len()];
    let lowest = mine.iter().map(|l| l.top).fold(f64::INFINITY, f64::min);
    let reaches = species_shade_reach(config, voxel_m);
    let reach = reaches.into_iter().max().unwrap_or(1);
    let (x0, z0) = (i64::from(receiver.site.x), i64::from(receiver.site.z));
    let w = i64::from(width);
    let xs: Vec<u32> = if 2 * reach + 1 >= w {
        (0..width).collect()
    } else {
        (-reach..=reach).map(|dx| (x0 + dx).rem_euclid(w) as u32).collect()
    };
    // A newcomer that will share its face — a woody seed coming up beside a ground cover —
    // stands in that face's plant's shade; one that replaces it (a cover over a cover, a
    // runner rooting through one) or lands on a bare face does not read the stand it
    // replaces (CONTEST).
    let shares_face = !config.species(receiver.species).ground_cover;
    let mut theirs: Vec<Shade> = Vec::with_capacity(4);
    // `dx`: the stand's slab's distance from the receiver's column along `x`, the shorter
    // way round.
    let mut visit = |s: &Stand, dx: i64| {
        let dz = near_dz(wrap, z0, s.site.z);
        if (s.site == receiver.site && !(shares_face && same_face_shades(s, receiver))) || dz > reach {
            return;
        }
        // RUNNER-SEARCH: its own species' reach, before any of its crown is computed. A stand
        // farther than that from the receiver's column along either axis has no layer whose
        // disc holds it (every layer's test below would skip it), so it adds nothing; most of
        // the window is small plants well out of their own reach of it.
        let own = reaches[s.species.index()];
        if dz > own || dx > own {
            return;
        }
        let sc = config.species(s.species);
        // The envelope first: a crown whose top is not above the receiver's lowest
        // layer shades none of it.
        if f64::from(s.site.y) + sc.crown_height(s.wood, voxel_m) < lowest {
            return;
        }
        theirs.clear();
        shade_layers_into(config, s, voxel_m, &mut theirs);
        for (k, layer) in mine.iter().enumerate() {
            for above in &theirs {
                let f = shade_share(above.band(), layer.band());
                if !(f > 0.0) {
                    continue;
                }
                let dx = wrapped_delta(above.x, layer.x, f64::from(width));
                let dz = wrapped_delta(above.z, layer.z, z_period);
                if dx * dx + dz * dz > above.radius * above.radius {
                    continue;
                }
                over[k] += f * above.depth;
            }
        }
    };
    // Column index: the rows the dz filter can pass (every row, when the window wraps onto
    // itself); a slab's stands in them, ascending, are the scan's survivors in its order.
    let rows: Option<Vec<u32>> = cols.and_then(|c| {
        let d = i64::from(c.depth());
        (2 * reach + 1 < d).then(|| {
            wrap.z_interval(z0 - reach, z0 + reach).map_or_else(Vec::new, |span| span.iter().collect())
        })
    });
    // RUNNER-SEARCH: by distance `d` along the farther axis, the species whose reach is at
    // least `d` (bits by `Species::index`). A column holding none of them has no stand the
    // visit would not turn away on its own reach, so its stands are not read at all.
    let far = reach.min(i64::from(width.max(view.config.depth))).max(0) as usize;
    let mut wide: Vec<u16> = vec![0; far + 1];
    for (d, bits) in wide.iter_mut().enumerate() {
        for (k, &r) in reaches.iter().enumerate() {
            if r >= d as i64 {
                *bits |= 1 << k;
            }
        }
    }
    let wide_at = |d: i64| usize::try_from(d).ok().and_then(|d| wide.get(d)).copied().unwrap_or(0);
    let mut gathered: Vec<u32> = Vec::new();
    for x in xs {
        let dx = wrap.dx(x0, i64::from(x)).abs();
        match (cols, &rows) {
            (Some(c), Some(rows)) => {
                c.gather_where(x, rows, |z| wide_at(dx.max(near_dz(wrap, z0, z))), &mut gathered);
                for &i in &gathered {
                    visit(&stands[i as usize], dx);
                }
            }
            (Some(c), None) => {
                for s in stands.range(c.slab(x)) {
                    visit(s, dx);
                }
            }
            (None, _) => {
                let a = stands.partition_point(|s| s.site.x < x);
                let b = stands.partition_point(|s| s.site.x <= x);
                for s in stands.range(a..b) {
                    visit(s, dx);
                }
            }
        }
    }
    let total: f64 = mine.iter().map(|l| l.stock).sum();
    let mut l = 0.0;
    let mut weighed = 0.0;
    for (k, layer) in mine.iter().enumerate() {
        let wgt = if total > 0.0 { layer.stock } else { layer.share };
        if !(wgt > 0.0) {
            continue;
        }
        l += wgt * open * (-over[k]).exp();
        weighed += wgt;
    }
    let l = if weighed > 0.0 { l / weighed } else { open };
    light_response(config.species(receiver.species), l)
}

/// What each gate of the germination predicate read at one site, and which of them
/// passed: [`Gates::passes`] is the predicate, so a caller that wants to know **why** a
/// site is refused reads the same numbers the model refused it on.
///
/// The reading is instantaneous: it describes the world at the tick it was taken and
/// nothing else. A count of eligible sites is therefore a statement about *that* moment —
/// after a warm-up, at introduction, at observation — and never about a settled habitat
/// unless the water budget says the stores have settled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gates {
    /// Soil voxels in the species' root box. Zero means there is no soil under this site
    /// at all: rock, or a box that falls outside the world.
    pub soil_voxels: usize,
    /// Mean [`available_water`] of the root box: 0 at the wilting point, 1 at
    /// field capacity. `None` for a box with no plant-available band in it at all. A
    /// dark site's cave damp is in it ([`SpeciesConfig::damp_available`]): it is what the
    /// pore gate read.
    pub mean_water: Option<f64>,
    /// Fraction of the root box's voxels at or above the species' `saturated_pore`.
    pub saturated_fraction: f64,
    /// Free water standing on the support face, metres.
    pub water_depth_m: f64,
    /// Sky visibility of the site: **terrain geometry only**, with no canopy in it, which
    /// is the boundary germination light has in this round.
    pub sky_visibility: f64,
    /// Dead wood in the species' **mycelium box**, as the reading was supplied: zero for a
    /// [`Trophic::Photo`] species, which never asks, and zero for a caller that read the
    /// gates off a `VoxelView` alone, which has no ground stocks in it.
    pub dead_wood: f64,
    /// Litter in the same box, on the same terms. It is the **other half of the substrate**
    /// a saprotroph eats, so the gate reads [`Gates::substrate`] and not this field or
    /// `dead_wood` alone: the two are reported apart only so a diagnosis can say which
    /// food a site holds.
    pub litter: f64,
    /// The pore-water gate: `mean_water >= establish_water_min`, on the available-water
    /// scale, and false for a box with no soil in it unless the site is dark enough for
    /// the cave damp to carry it.
    pub pore_ok: bool,
    /// `saturated_fraction <= establish_saturated_max`.
    pub aeration_ok: bool,
    /// `water_depth_m <= drown_depth_m`.
    pub depth_ok: bool,
    /// `sky_visibility >= establish_light_min` — and **always true for a saprotroph**,
    /// which has no light gate at all, because it does not eat light.
    pub light_ok: bool,
    /// `substrate() >= establish_substrate_min` — and **always true for a `Photo`
    /// species**, whose substrate gate is open by construction.
    pub substrate_ok: bool,
    /// The site's darkness for this species ([`SpeciesConfig::darkness`] of
    /// `sky_visibility`): what the cave damp and the dark substrate gate read. Zero for a
    /// species with no dark habitat.
    pub darkness: f64,
    /// Settled standing water on the site or beside it, metres
    /// ([`standing_water_beside`]). Read only for a species with a
    /// `water_depth_min_m`; zero, unread, for every other.
    pub standing_depth_m: f64,
    /// `standing_depth_m >= water_depth_min_m` — and **always true** for a species with
    /// no standing-water requirement.
    pub standing_ok: bool,
    /// The site is natural ground, not a built wall or door ([`built_site`]): nothing
    /// establishes on a built cell (colony P1, MAT-BUILT).
    pub ground_ok: bool,
    /// The share of the root box's cells that are soil: `soil_voxels` over the whole box,
    /// `rooting_depth` × (2 · `rooting_radius` + 1)² cells, so a cell past the floor or a
    /// wall counts as not soil, as rock would. Read only for a species with a thin-soil gate
    /// (`establish_soil_share_max` below 1); zero, unread, for every other, and for a
    /// species with no root box.
    pub soil_share: f64,
    /// `soil_share <= establish_soil_share_max` — and **always true** at the default
    /// 1.0, which is no thin-soil gate.
    pub soil_ok: bool,
}

impl Gates {
    /// The substrate the box holds: `dead_wood + litter`, which is what
    /// [`SpeciesConfig::establish_substrate_min`] is compared against and what a
    /// saprotroph's income is drawn from. A fungus eats both.
    pub fn substrate(&self) -> f64 {
        self.dead_wood + self.litter
    }

    /// The predicate itself: every gate, and nothing else.
    pub fn passes(&self) -> bool {
        self.pore_ok
            && self.aeration_ok
            && self.depth_ok
            && self.light_ok
            && self.substrate_ok
            && self.standing_ok
            && self.ground_ok
            && self.soil_ok
    }
}

/// How far a **founder-sized adult**'s light income goes toward its own upkeep at a site
/// with this much sky: `assimilation · L_eff(sky) · α / maintenance`, per unit of wood.
/// Both sides are proportional to the stand's wood, so the ratio is the same whatever
/// size the founder is planted at.
///
/// One or more means an adult can hold its own here; below one it cannot, whatever the
/// **seed** gate says — passing a germination threshold does not establish that a large
/// founder can maintain itself (`design/terrain-generation-plan-2026-09-21.md` §5). Every
/// other term in §4.2's income — the mineral Monod, the moisture multiplier, the stress
/// factor — only reduces it, so this is a necessary condition and never a promise.
///
/// A [`Trophic::Saprotroph`] has no light income at all and is not judged on light: it
/// returns infinity, and its substrate gate is the one that binds.
pub fn adult_light_cover(sc: &SpeciesConfig, sky_visibility: f64) -> f64 {
    match sc.trophic {
        Trophic::Saprotroph => f64::INFINITY,
        Trophic::Photo if sc.maintenance > 0.0 => {
            sc.assimilation * light_response(sc, sky_visibility) * sc.alpha / sc.maintenance
        }
        Trophic::Photo => f64::INFINITY,
    }
}

/// The gates at one site for one species, reading sky visibility straight off the view and
/// the substrate as **nothing**, for a caller outside a tick (a harness picking founders, a
/// presenter shading the sites a species could take).
///
/// A `VoxelView` holds no ground stocks, so for a [`Trophic::Saprotroph`] this reports
/// `substrate_ok: false` and refuses; [`crate::FloraView::establishment_gates`] reads the
/// substrate off the flora's own ground.
pub fn establishment_gates(view: &VoxelView<'_>, site: Site, sc: &SpeciesConfig) -> Gates {
    let sky_visibility = view.sky_visibility(site.x as i64, site.y, site.z);
    establishment_gates_with_sky(view, site, sc, sky_visibility, 0.0, 0.0)
}

/// **The germination predicate**, gate by gate: every other entry point reads its sky
/// visibility and substrate and calls this. `sky_visibility` is
/// [`VoxelView::sky_visibility`] (or a cache of it: [`crate::SkyCache`], or a tick's
/// memoized sky); `dead_wood` and `litter` are the species' mycelium box's two stocks,
/// zero for a caller with no ground.
pub fn establishment_gates_with_sky(
    view: &VoxelView<'_>,
    site: Site,
    sc: &SpeciesConfig,
    sky_visibility: f64,
    dead_wood: f64,
    litter: f64,
) -> Gates {
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::add(cubarium_voxel::profile::Count::GatesEvaluated, 1);
    let box_ = root_box(view, site, sc);
    let darkness = sc.darkness(sky_visibility);
    // The cave damp: a dark site reads at least `dark_damp · darkness`, soil or not.
    let mean_water = sc.damp_available(mean_available(view, &box_), darkness);
    let saturated_fraction = saturated_fraction(view, &box_, sc);
    let water_depth_m = view.water_depth_m(site.x as i64, site.y, site.z);
    let standing_depth_m = if sc.water_depth_min_m > 0.0 {
        standing_water_beside(view, site)
    } else {
        0.0
    };
    // The thin-soil gate's reading: counted only for a species that sets the gate, zero
    // (and unread) for every other.
    let soil_share = if sc.establish_soil_share_max < 1.0 {
        let side = f64::from(2 * sc.rooting_radius + 1);
        let cells = f64::from(sc.rooting_depth) * side * side;
        if cells > 0.0 { box_.len() as f64 / cells } else { 0.0 }
    } else {
        0.0
    };
    Gates {
        soil_voxels: box_.len(),
        mean_water,
        saturated_fraction,
        water_depth_m,
        sky_visibility,
        dead_wood,
        litter,
        pore_ok: mean_water.is_some_and(|mean| mean >= sc.establish_water_min),
        aeration_ok: saturated_fraction <= sc.establish_saturated_max,
        depth_ok: water_depth_m <= sc.drown_depth_m,
        light_ok: match sc.trophic {
            Trophic::Photo => sky_visibility >= sc.establish_light_min,
            // No light gate for a saprotroph: `design/theoretical-biosphere-2026-09-16.md`
            // §6's "no light income" applies on the way in as well. A fungus in the dark
            // under a closed canopy is a fungus in its habitat.
            Trophic::Saprotroph => true,
        },
        substrate_ok: substrate_open(sc, dead_wood, litter, darkness),
        darkness,
        standing_depth_m,
        standing_ok: sc.water_depth_min_m <= 0.0 || standing_depth_m >= sc.water_depth_min_m,
        ground_ok: !built_site(view, site),
        soil_share,
        soil_ok: sc.establish_soil_share_max >= 1.0 || soil_share <= sc.establish_soil_share_max,
    }
}

/// The substrate gate ([`Gates::substrate_ok`]) for a mycelium box holding `dead_wood` and
/// `litter`, at `darkness`: always open for a [`Trophic::Photo`] species. A saprotroph's
/// opens on enough substrate, or, by the optional legacy seep, on a dark enough face when
/// the species does not require substrate.
pub(crate) fn substrate_open(sc: &SpeciesConfig, dead_wood: f64, litter: f64, darkness: f64) -> bool {
    match sc.trophic {
        Trophic::Photo => true,
        Trophic::Saprotroph => {
            dead_wood + litter >= sc.establish_substrate_min
                || (!sc.substrate_required && sc.dark_establish_min > 0.0 && darkness >= sc.dark_establish_min)
        }
    }
}

/// Whether `site`'s support cell is a **built** wall or door ([`Material::is_built`]). No
/// plant, cover, vine or seed bank establishes on one, and a site whose cell is built over
/// loses its plants as a buried one does ([`prune_unsupported`]).
pub(crate) fn built_site(view: &VoxelView<'_>, site: Site) -> bool {
    site.y < view.config.height
        && site.z < view.config.depth
        && view.material_at(i64::from(site.x), site.y, site.z).is_built()
}

/// The deepest **settled standing water** on `site`'s own face or beside it, metres:
/// [`VoxelView::standing_depth_m`] on the site, and on
/// the highest support face of each of the four neighbouring columns **at or below** the
/// site's face, when its standing water reaches up to the site's own support voxel —
/// water lapping at the bank, and not a pool at the foot of a cliff beside it.
/// **A species' water band** at `site`: at least [`SpeciesConfig::water_depth_min_m`] of
/// standing water on or beside it ([`standing_water_beside`]) and no more than
/// [`SpeciesConfig::drown_depth_m`] over its face — the germination gates' `standing_ok`
/// and `depth_ok` together, where a rootstock species' shoots can stand.
pub(crate) fn in_water_band(view: &VoxelView<'_>, site: Site, sc: &SpeciesConfig) -> bool {
    (sc.water_depth_min_m <= 0.0 || standing_water_beside(view, site) >= sc.water_depth_min_m)
        && view.water_depth_m(site.x as i64, site.y, site.z) <= sc.drown_depth_m
}

pub(crate) fn standing_water_beside(view: &VoxelView<'_>, site: Site) -> f64 {
    let c = view.config;
    let x = site.x as i64;
    let mut best = view.standing_depth_m(x, site.y, site.z);
    let bank_m = f64::from(site.y) * c.voxel_m;
    for col in c.wrap().neighbours4(site.z as usize * c.width as usize + site.x as usize) {
        if col == usize::MAX { continue; }
        let (nx, nz) = ((col % c.width as usize) as i64, (col / c.width as usize) as u32);
        // The neighbour's highest face at or below the site's: the ground beside the
        // bank. A face under that one is under solid and its water cannot be beside it.
        let Some(y) = (0..=site.y).rev().find(|&y| view.is_support(nx, y, nz)) else {
            continue;
        };
        let depth = view.standing_depth_m(nx, y, nz);
        if depth > 0.0 && f64::from(y + 1) * c.voxel_m + depth >= bank_m {
            best = best.max(depth);
        }
    }
    best
}

#[cfg(test)]
#[path = "night_budget_tests.rs"]
mod night_budget_tests;
#[cfg(test)]
#[path = "fruit_rain_tests.rs"]
mod fruit_rain_tests;
#[cfg(test)]
#[path = "fruit_rain_indep_tests.rs"]
mod fruit_rain_indep_tests;
#[cfg(test)]
#[path = "runner_support_tests.rs"]
mod runner_support_tests;
#[cfg(test)]
#[path = "rootstock_tests.rs"]
mod rootstock_tests;
#[cfg(test)]
#[path = "rootstock_indep_tests.rs"]
mod rootstock_indep_tests;

#[cfg(test)]
#[path = "gc_perf_drink_tests.rs"]
mod gc_perf_drink_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Species;

    #[test]
    fn sliced_ground_areas_and_steps_match_the_whole_world_pass_bit_for_bit() {
        use crate::spread::SliceMap;
        use cubarium_voxel::{Config, Topology};

        for topology in [Topology::Ring, Topology::Torus] {
            for tile in [0, 3] {
                let mut world = World::empty(Config {
                    width: 13, depth: 10, height: 6, topology, voxel_m: 0.25,
                    ..Config::default()
                });
                let voxel_m = world.config().voxel_m;
                let mut config = FloraConfig {
                    step_every: 4, plant_slices: 4, plant_slice_tile: tile,
                    groundcover_field: true, groundcover_founder_cover: 0.37,
                    ..FloraConfig::for_voxel_size(voxel_m)
                };
                for species in [Species::Bloomcrown, Species::Vaulttree, Species::Springturf] {
                    let sc = config.species_mut(species);
                    sc.transpiration_m_per_s = 0.002;
                    sc.foliage_kg_per_unit = 1.0;
                    sc.specific_leaf_area_m2_per_kg = 10.0;
                    sc.rooting_radius = 0;
                    sc.wilt_water = 0.0;
                    sc.full_water = 0.5;
                    sc.propagule_rate = 0.0;
                    if !sc.ground_cover {
                        sc.crown_radius_m = [3.25 * voxel_m; 2];
                        sc.profile = crate::SpeciesConfig::one_stage(vec![
                            crate::SpeciesConfig::foliage_layer([0.5, 1.0], 1.0, 1.0, 0.0),
                        ]);
                    }
                }
                let mut flora = Flora::new(config);
                let face_water = world.config().materials.field_capacity(Material::Soil)
                    * world.config().materials.pore_capacity(Material::Soil) * world.config().voxel_volume();
                for z in 0..10 {
                    for x in 0..13 {
                        world.apply(WorldCommand::AddWater { x, y: 1, z, volume_m3: face_water });
                        world.apply(WorldCommand::SetMaterial { x, y: 1, z, material: Material::Soil });
                    }
                }
                // x=12 is across the x seam from x=0, and z=9 is across the z seam
                // only on the torus. x=2 and x=4 straddle the first band/tile boundary.
                for (x, z, species) in [
                    (0, 0, Species::Vaulttree), (12, 0, Species::Bloomcrown),
                    (0, 9, Species::Vaulttree), (2, 2, Species::Bloomcrown),
                    (4, 2, Species::Vaulttree), (6, 4, Species::Bloomcrown),
                    (9, 6, Species::Vaulttree), (12, 0, Species::Springturf),
                    (0, 9, Species::Springturf), (3, 2, Species::Springturf),
                    (4, 2, Species::Springturf), (10, 6, Species::Springturf),
                ] {
                    let wood = flora.config.species(species).wood_max;
                    assert!(flora.apply(&world, crate::Command::Seed { x, z, species, wood }));
                }
                // Add unequal sub-face cover to the closed columns, so the order of
                // floating-point additions and the omission of a competitor are observable.
                flora.stands.iter_mut().find(|s| s.site.x == 2).unwrap().foliage *= 0.037;
                flora.stands.iter_mut().find(|s| s.site.x == 6).unwrap().cured = true;
                flora.field.cells.iter_mut().find(|c| c.site.x == 10).unwrap().stocks[0].cured = true;
                let (_, field) = flora.transpiring_ground_m2(world.config());
                assert!(field[0] < 0.37 * world.config().cell_area(), "fixture must exceed closure");

                // The whole pass's field areas of the slice's own stocks (GC-SLICE: a spread
                // step reads only its own cells, each against its column's whole competition).
                fn slice_of_field(f: &Flora, act: &Active, field: &[f64]) -> Vec<f64> {
                    let owners: Vec<Site> = f.field.sorted().flat_map(|c| c.stocks.iter().map(move |_| c.site)).collect();
                    assert_eq!(owners.len(), field.len());
                    field.iter().zip(&owners).filter(|(_, s)| act.has(**s)).map(|(a, _)| *a).collect()
                }
                // Switching the field off leaves existing stocks in the field; they step on
                // the stand clock's slices with the stands.
                flora.config.groundcover_field = false;
                let wood = flora.config.springturf.wood_max;
                assert!(flora.apply(&world, crate::Command::Seed { x: 1, z: 2, species: Species::Springturf, wood }));
                let mut reference = flora.clone();
                let mut reference_world = world.clone();
                let mut worldless = flora.clone();
                worldless.crowns = Default::default();
                let mut visited = [false; 4];
                for _ in 0..4 {
                    world.step();
                    reference_world.step();
                    let (span, act) = advance(&mut reference, true, &reference_world).unwrap();
                    let step_slice = act.index();
                    visited[step_slice as usize] = true;
                    let mut step = prep_with_areas(&mut reference, &reference_world, 2, span, act, |f, grid, act, mine| {
                        let (all, field) = f.transpiring_ground_m2(grid);
                        let expected: Vec<_> = mine.iter().map(|&i| all[i as usize]).collect();
                        let field = slice_of_field(f, act, &field);
                        let (got, got_field) = f.step_ground_m2(grid, act, mine);
                        let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
                        assert_eq!(bits(&got), bits(&expected), "{topology:?}, tile={tile}, slice={}", act.index());
                        assert_eq!(bits(&got_field), bits(&field), "{topology:?}, tile={tile}, slice={}", act.index());
                        // PAR-START: split over the pool from one stand and one column a worker.
                        for threads in [2, 8] {
                            let (got, got_field) = with_test_pieces(false, 1, || f.step_ground_m2_with(grid, act, mine, threads));
                            assert_eq!(bits(&got), bits(&expected), "{topology:?}, tile={tile}, {threads} threads");
                            assert_eq!(bits(&got_field), bits(&field), "{topology:?}, tile={tile}, {threads} threads");
                        }
                        (expected, field)
                    });
                    step.read(&reference, &reference_world, 2);
                    drink_close(&mut reference, &mut step, &mut Target::Now(&mut reference_world), 2);
                    finish_step(&mut reference, &reference_world, step, 2);
                    flora.step_clocked(&mut world, 2);
                    assert!(crate::snapshot::encode(&flora) == crate::snapshot::encode(&reference),
                        "flora differs after {topology:?}, tile={tile}, slice={}", step_slice);
                }
                assert!(visited.into_iter().all(|v| v));

                let grid = world.config();
                let (all, field) = worldless.transpiring_ground_m2(grid);
                let map = SliceMap::new(4, tile, grid.wrap());
                for k in 0..map.count() {
                    let act = Active::slice(map.clone(), k);
                    let mine = act.stands(&worldless.stands);
                    let (got, got_field) = worldless.step_ground_m2(grid, &act, &mine);
                    assert_eq!(got.len(), mine.len());
                    for (area, i) in got.into_iter().zip(mine) {
                        assert_eq!(area.to_bits(), all[i as usize].to_bits());
                    }
                    assert_eq!(got_field.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                        slice_of_field(&worldless, &act, &field).iter().map(|x| x.to_bits()).collect::<Vec<_>>());
                }
            }
        }
    }

    #[test]
    fn cached_root_coordinates_read_live_material_and_water() {
        let (mut flora, mut world) = crowded(3, 4, 0.0, 17);
        let site = Site { x: 0, y: 3, z: 0 };
        let stand = crate::seeds::newborn_stand(&flora.config, site, Species::Springturf);
        let sc = flora.config.species_mut(stand.species);
        sc.rooting_depth = 3;
        // Wider than the ring: repeated wrapped coordinates must remain repeated.
        sc.rooting_radius = 2;
        let sc = flora.config.species(stand.species);
        let stands = StandStore::from(vec![stand]);
        let mut roots = RootGeometry::default();
        let (mut cached_water, mut walked_box, mut walked_water) =
            (Vec::new(), Vec::new(), Vec::new());
        for round in 0..3 {
            if round > 0 {
                world.apply(WorldCommand::SetMaterial {
                    x: 0,
                    y: 2,
                    z: 0,
                    material: if round == 1 {
                        Material::Rock
                    } else {
                        Material::Soil
                    },
                });
                world.apply(WorldCommand::AddWater {
                    x: 1,
                    y: 2,
                    z: 0,
                    volume_m3: world.config().voxel_volume(),
                });
            }
            let view = world.view();
            roots.sync(&view, &flora.config, &stands, &[0]);
            let cached =
                read_root_coords(&view, &roots.boxes[0], sc.saturated_pore, &mut cached_water);
            let walked = read_root_box(
                &view,
                site,
                sc.rooting_depth,
                sc.rooting_radius,
                sc.saturated_pore,
                &mut walked_box,
                &mut walked_water,
            );
            assert_eq!(cached, walked);
            assert_eq!(roots.boxes[0].cells, walked_box);
            assert_eq!(cached_water, walked_water);
        }
    }

    #[test]
    fn root_coordinates_follow_stands_parameters_and_world_dimensions() {
        let (mut flora, mut world) = crowded(6, 5, 0.0, 19);
        let sites = [
            Site { x: 0, y: 2, z: 0 },
            Site { x: 1, y: 1, z: 1 },
            Site { x: 2, y: 2, z: 2 },
        ];
        let stands: Vec<Stand> = sites
            .iter()
            .map(|&site| crate::seeds::newborn_stand(&flora.config, site, Species::Springturf))
            .collect();
        let mut stands = StandStore::from(stands);
        let mut roots = RootGeometry::default();
        for round in 0..6 {
            match round {
                1 => {
                    stands.remove_at(&[1]);
                }
                2 => {
                    let born = crate::seeds::newborn_stand(&flora.config, sites[1], Species::Velvetpad);
                    assert_eq!(insert_sorted_at(&flora.config, &mut stands, vec![born]), vec![1]);
                }
                3 => {
                    let sc = flora.config.species_mut(Species::Springturf);
                    sc.rooting_depth = 0;
                    sc.rooting_radius = 4;
                }
                4 => {
                    world = crowded(3, 3, 0.0, 23).1;
                }
                _ => {}
            }
            let view = world.view();
            let c = view.config;
            roots.sync(&view, &flora.config, &stands, &(0..stands.len() as u32).collect::<Vec<u32>>());
            assert_eq!(roots.boxes.len(), stands.len());
            for (b, stand) in roots.boxes.iter().zip(&stands) {
                let sc = flora.config.species(stand.species);
                assert!(b.matches(stand, (sc.rooting_depth, sc.rooting_radius)));
                let span = sc.rooting_depth.min(stand.site.y + 1);
                let r = i64::from(sc.rooting_radius);
                let mut expected = Vec::new();
                if span > 0 {
                    for dz in -r..=r {
                        let z = i64::from(stand.site.z) + dz;
                        if z < 0 || z >= i64::from(c.depth) {
                            continue;
                        }
                        for y in stand.site.y + 1 - span..=stand.site.y {
                            // Each column once: the whole ring from column 0 when the box is
                            // wider than the ring.
                            let cols: Vec<i64> = if 2 * r + 1 >= i64::from(c.width) {
                                (0..i64::from(c.width)).collect()
                            } else {
                                (-r..=r).map(|dx| i64::from(stand.site.x) + dx).collect()
                            };
                            for x in cols {
                                let i = c.index(x, y, z as u32);
                                if view.material[i] == Material::Soil {
                                    expected.push(i);
                                }
                            }
                        }
                    }
                }
                assert_eq!(b.cells, expected);
            }
        }
    }

    #[test]
    fn root_geometry_does_not_reuse_another_worlds_same_revision() {
        let (flora, mut a) = crowded(3, 3, 0.0, 31);
        let mut b = a.clone();
        a.apply(WorldCommand::SetMaterial {
            x: 0,
            y: 1,
            z: 0,
            material: Material::Rock,
        });
        b.apply(WorldCommand::SetMaterial {
            x: 1,
            y: 1,
            z: 0,
            material: Material::Rock,
        });
        assert_eq!(a.terrain_version(), b.terrain_version());
        let stand = crate::seeds::newborn_stand(
            &flora.config,
            Site { x: 0, y: 1, z: 0 },
            Species::Springturf,
        );
        let mut roots = RootGeometry::default();
        let stands = StandStore::from(vec![stand]);
        for world in [&a, &b, &a] {
            let view = world.view();
            roots.sync(&view, &flora.config, &stands, &[0]);
            let mut expected = Vec::new();
            root_box_into(
                &view,
                stand.site,
                flora.config.species(stand.species),
                &mut expected,
            );
            assert_eq!(roots.boxes[0].cells, expected);
        }
    }

    /// **The column walks find the site list's entries in its order** (SPEED-MATURE):
    /// a mycelium box's ground entries found column by column — through the site-sorted
    /// ground, and through a [`GroundIndex`] — are the entries the site list finds, in its
    /// order, so the sums over them are its sums to the bit. On a hand-built ground: sites
    /// at several rows in and around boxes on a small ring, near its wrap and its ends, a
    /// box radius from 0 to 3 and a reach from 0 to 2.
    #[test]
    fn the_column_walks_find_the_site_lists_entries_in_its_order() {
        let world = cubarium_voxel::World::empty(cubarium_voxel::Config {
            width: 11,
            height: 12,
            depth: 7,
            voxel_m: 0.25,
            seed: 3,
            ..cubarium_voxel::Config::default()
        });
        let view = world.view();
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = |n: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % n
        };
        let mut ground: Vec<Ground> = Vec::new();
        for _ in 0..260 {
            let site = Site { x: next(11) as u32, y: next(12) as u32, z: next(7) as u32 };
            if ground.iter().any(|g| g.site == site) {
                continue;
            }
            let mut g = Ground::new(site, 0.1);
            g.litter = next(1000) as f64 * 1.37e-3;
            g.dead_wood = next(1000) as f64 * 0.71e-3;
            ground.push(g);
        }
        ground.sort_by_key(|g| g.site);
        let index = GroundIndex::build(&ground, 11, 7);
        let mut sc = FloraConfig::default().species(Species::Glowcap).clone();
        let (mut found, mut walked) = (Vec::new(), Vec::new());
        let mut boxes = 0;
        for r in 0..=3u32 {
            for reach in 0..=2u32 {
                sc.rooting_radius = r;
                sc.substrate_reach_up_down = reach;
                for _ in 0..40 {
                    let site = Site { x: next(11) as u32, y: next(12) as u32, z: next(7) as u32 };
                    let want: Vec<usize> = mycelium_sites(&view, site, &sc)
                        .into_iter()
                        .filter_map(|s| ground.binary_search_by_key(&s, |g| g.site).ok())
                        .collect();
                    let b = MyceliumBox::of(&view, site, &sc);
                    assert!(!b.may_repeat());
                    b.ground_sorted(&ground, &mut found);
                    b.ground_indexed(&index, &mut walked);
                    let found: Vec<usize> = found.iter().map(|e| e.1).collect();
                    let walked: Vec<usize> = walked.iter().map(|e| e.1).collect();
                    assert_eq!(found, want, "r {r} reach {reach} at {site:?}, by the sorted ground");
                    assert_eq!(walked, want, "r {r} reach {reach} at {site:?}, by the index");
                    let (mut dead_wood, mut litter) = (0.0, 0.0);
                    for &gi in &want {
                        dead_wood += ground[gi].dead_wood;
                        litter += ground[gi].litter;
                    }
                    let got = substrate_pools_in_box(&view, &ground, site, &sc);
                    assert_eq!((got.0.to_bits(), got.1.to_bits()), (dead_wood.to_bits(), litter.to_bits()));
                    boxes += usize::from(want.len() > 1);
                }
            }
        }
        assert!(boxes > 100, "too few boxes held more than one entry: {boxes}");
    }

    #[test]
    fn mycelium_skips_distant_ground_in_long_rows() {
        let world = World::empty(cubarium_voxel::fixture::torus(3, 5, 128));
        let view = world.view();
        let mut sc = FloraConfig::default().glowcap;
        sc.rooting_radius = 1;
        sc.substrate_reach_up_down = 1;
        let site = Site { x: 1, y: 2, z: 64 };
        let mut ground = Vec::new();
        for x in 0..3 {
            for y in 1..=3 {
                for z in 0..128 {
                    ground.push(Ground::new(Site { x, y, z }, 0.0));
                }
            }
        }
        // Scanning every z in these nine rows would visit all 1,152 entries.
        let mut found = Vec::new();
        let scanned = MyceliumBox::of(&view, site, &sc).ground_sorted(&ground, &mut found);
        assert_eq!(found.len(), 27);
        assert!(scanned <= 9 * 4, "{scanned} candidates for nine three-site intervals");
    }

    #[test]
    fn mycelium_reads_live_stocks_across_seams_and_in_repeated_boxes() {
        for (width, depth, r) in [(7, 9, 2), (5, 5, 2), (4, 4, 3)] {
            let world = World::empty(cubarium_voxel::fixture::torus(width, 5, depth));
            let view = world.view();
            let mut sc = FloraConfig::default().glowcap;
            sc.rooting_radius = r;
            sc.substrate_reach_up_down = 1;
            let site = Site { x: 0, y: 1, z: 0 };
            let mut ground = Vec::new();
            for x in 0..width {
                for y in 0..4 {
                    for z in 0..depth {
                        let s = Site { x, y, z };
                        if s != site {
                            let mut g = Ground::new(s, 0.0);
                            g.dead_wood = 0.1 * (1 + ground.len()) as f64;
                            ground.push(g);
                        }
                    }
                }
            }
            let sites = mycelium_sites(&view, site, &sc);
            let check = |ground: &[Ground]| {
                let want: Vec<_> = sites.iter()
                    .filter_map(|s| ground.binary_search_by_key(s, |g| g.site).ok()).collect();
                let b = MyceliumBox::of(&view, site, &sc);
                if !b.may_repeat() {
                    let mut found = Vec::new();
                    b.ground_sorted(ground, &mut found);
                    assert!(found.iter().map(|e| e.1).eq(want.iter().copied()));
                }
                let expected = want.iter().fold((0.0, 0.0), |(w, l), &i| {
                    (w + ground[i].dead_wood, l + ground[i].litter)
                });
                assert_eq!(substrate_pools_in_box(&view, ground, site, &sc), expected);
            };
            check(&ground);
            let gi = ground_slot(&mut ground, site);
            ground[gi].litter = 2.0;
            check(&ground);
            ground[gi].litter = 0.25;
            check(&ground);
        }
    }

    #[test]
    fn a_share_is_proportional_and_never_zero_over_zero() {
        let accepted = 0.6;
        let (a, b) = (0.25, 0.75);
        let total = a + b;
        let sa = split_proportional(accepted, a, total);
        let sb = split_proportional(accepted, b, total);
        assert!(
            (sa + sb - accepted).abs() < 1e-15,
            "{sa} + {sb} != {accepted}"
        );
        assert!(
            (sb / sa - 3.0).abs() < 1e-12,
            "three times the demand, three times the share"
        );
        assert_eq!(split_proportional(1.0, 0.0, 0.0), 0.0);
        assert_eq!(split_proportional(0.0, 1.0, 1.0), 0.0);
        // One demander asking for the whole total takes all of it, exactly.
        assert_eq!(split_proportional(0.4, 1.0, 1.0), 0.4);
    }

    /// The aeration target's two ends and its middle, straight off the two species'
    /// placeholders: zero anywhere a species would germinate, one where there is no air
    /// left at all, and in proportion between. Umbrellafrond's ceiling of 1.0 is the
    /// degenerate case, and it means no saturation stress anywhere.
    #[test]
    fn the_aeration_target_is_zero_up_to_the_tolerance_and_one_at_full_saturation() {
        let bloom = SpeciesConfig::bloomcrown();
        assert_eq!(bloom.establish_saturated_max, 0.25);
        assert_eq!(aeration_target(0.0, &bloom), 0.0);
        assert_eq!(
            aeration_target(2.0 / 18.0, &bloom),
            0.0,
            "two saturated voxels of eighteen"
        );
        assert_eq!(
            aeration_target(0.25, &bloom),
            0.0,
            "at the tolerance, not past it"
        );
        assert!((aeration_target(0.5, &bloom) - 1.0 / 3.0).abs() < 1e-15);
        assert_eq!(aeration_target(1.0, &bloom), 1.0);

        let frond = SpeciesConfig::umbrellafrond();
        assert_eq!(frond.establish_saturated_max, 1.0);
        for f in [0.0, 0.5, 0.999, 1.0] {
            assert_eq!(aeration_target(f, &frond), 0.0, "umbrellafrond at f = {f}");
        }
    }

    /// A world of one soil slab holding `pore` of soil's own pore capacity: bedrock at
    /// `y = 0`, soil at `y = 1..=2`, air above, so every column's support face is `y = 2`
    /// in open sky. Built the way the integration fixtures build one — water into the void
    /// first, then the conversion — because `AddWater` will not push pore water into a
    /// voxel that is already solid.
    fn slab(width: u32, pore: f64) -> World {
        let config = cubarium_voxel::Config {
            width,
            height: 8,
            depth: 1,
            voxel_m: 1.0,
            seed: 5,
            ..cubarium_voxel::Config::default()
        };
        let mut w = World::empty(config);
        for x in 0..width as i64 {
            for y in 1..=2u32 {
                let want = pore
                    * w.config().materials.pore_capacity(Material::Soil)
                    * w.config().voxel_volume();
                let got = w.apply(WorldCommand::AddWater {
                    x,
                    y,
                    z: 0,
                    volume_m3: want,
                });
                assert!((got - want).abs() < 1e-12, "the void took {got} of {want}");
                w.apply(WorldCommand::SetMaterial {
                    x,
                    y,
                    z: 0,
                    material: Material::Soil,
                });
            }
        }
        w
    }

    /// The gates say which one shut. Read on a slab
    /// that passes everything, then on the three ways to fail it that a world can produce
    /// without touching a config: no soil in the root box, a saturated box, and standing
    /// water over the face.
    #[test]
    fn the_gates_are_the_predicate_and_they_say_which_one_shut() {
        let sc = SpeciesConfig::bloomcrown();
        let mut world = slab(4, 0.6);
        let site = Site { x: 1, y: 2, z: 0 };
        let view = world.view();
        let g = establishment_gates(&view, site, &sc);
        assert!(g.passes(), "{g:?}");
        assert_eq!(g.soil_voxels, 6, "three columns of two soil rows: {g:?}");
        assert_eq!(
            (g.pore_ok, g.aeration_ok, g.depth_ok, g.light_ok),
            (true, true, true, true)
        );
        assert_eq!(g.saturated_fraction, 0.0);
        assert_eq!(g.water_depth_m, 0.0);
        assert_eq!(g.sky_visibility, 1.0, "open sky");
        let a = available_water(&Materials::DEFAULT, Material::Soil, 0.6);
        assert!((g.mean_water.expect("soil") - a).abs() < 1e-12);

        // A site with no soil under it at all: the pore gate shuts, and the saturated
        // fraction of an empty box is zero rather than waterlogged.
        let mut rock = slab(4, 0.6);
        for x in 0..3i64 {
            for y in 1..=2u32 {
                rock.apply(WorldCommand::SetMaterial {
                    x,
                    y,
                    z: 0,
                    material: Material::Rock,
                });
            }
        }
        let view = rock.view();
        let g = establishment_gates(&view, site, &sc);
        assert_eq!(g.soil_voxels, 0, "{g:?}");
        assert_eq!(g.mean_water, None);
        assert!(!g.pore_ok && g.aeration_ok, "{g:?}");
        assert!(!g.passes());

        // A wholly saturated root box: the aeration gate shuts and the pore gate does not.
        let wet = slab(4, 0.98);
        let view = wet.view();
        let g = establishment_gates(&view, site, &sc);
        assert!(g.pore_ok && !g.aeration_ok, "{g:?}");
        assert_eq!(g.saturated_fraction, 1.0);
        assert!(!g.passes());

        // Standing water deeper than the species tolerates: the depth gate shuts.
        world.apply(WorldCommand::AddWater {
            x: 1,
            y: 3,
            z: 0,
            volume_m3: 0.2,
        });
        let view = world.view();
        let g = establishment_gates(&view, site, &sc);
        assert!(g.water_depth_m > sc.drown_depth_m && !g.depth_ok, "{g:?}");
        assert!(g.pore_ok && g.aeration_ok && g.light_ok, "{g:?}");
        assert!(!g.passes());
    }

    /// One draw is one draw: the same world, site and tick give the same index, a
    /// different tick gives a different sequence, and every candidate is reachable.
    #[test]
    fn a_keyed_draw_is_reproducible_and_covers_its_candidates() {
        let once = Rng::keyed(DOMAIN_DISPERSAL, 7, 1234, 99).below(4);
        let again = Rng::keyed(DOMAIN_DISPERSAL, 7, 1234, 99).below(4);
        assert_eq!(once, again, "the same key drew twice");
        let mut seen = [0usize; 4];
        for tick in 0..400u64 {
            seen[Rng::keyed(DOMAIN_DISPERSAL, 7, 1234, tick).below(4)] += 1;
        }
        assert!(
            seen.iter().all(|&n| n > 60),
            "four candidates over 400 ticks: {seen:?}"
        );
        assert_eq!(seen.iter().sum::<usize>(), 400);
    }

    #[test]
    fn the_ramp_is_a_ramp_and_a_degenerate_one_is_a_step() {
        assert_eq!(ramp(0.1, 0.2, 0.6), 0.0);
        assert_eq!(ramp(0.2, 0.2, 0.6), 0.0);
        assert_eq!(ramp(0.6, 0.2, 0.6), 1.0);
        assert_eq!(ramp(0.9, 0.2, 0.6), 1.0);
        assert!((ramp(0.4, 0.2, 0.6) - 0.5).abs() < 1e-15);
        assert_eq!(ramp(0.3, 0.5, 0.5), 0.0);
        assert_eq!(ramp(0.5, 0.5, 0.5), 1.0);
    }

    /// **Two fungi on one log, with unequal demands.** `feed` itself, not the
    /// scalar arithmetic under it: the collect-then-withdraw rule is what makes two
    /// mycelia *share* a log instead of the earlier one in the sweep eating its fill, and
    /// until now only [`split_proportional`] was tested, which is not `feed` and not its
    /// three-currency remainder.
    ///
    /// Two glowcaps on adjacent faces, `W` 0.02 and 0.06, so their demands are `2e-5` and
    /// `6e-5` — one to three — and one shared log on the first one's face holding `4e-5` of
    /// organic matter, **half** of what the two ask for, with a declared `3e-6` of mineral
    /// and `5e-4` of energy so that the three receipts are distinguishable numbers.
    ///
    /// All three currencies split one to three, the pool is left at exactly zero in all
    /// three with no float dust claiming to be a stock, and the last demander takes each
    /// remainder so that what the pool lost and what the stands received are the same
    /// number and not the same number to a few ulps.
    #[test]
    fn two_fungi_share_one_log_in_proportion_to_their_demand() {
        let world = slab(4, 0.6);
        let mut config = FloraConfig::default();
        config.glowcap.substrate_budgeted = false;
        let mut flora = Flora::new(config);
        for (x, wood) in [(1i64, 0.02), (2, 0.06)] {
            assert!(flora.apply(
                &world,
                crate::Command::Seed {
                    x,
                    z: 0,
                    species: Species::Glowcap,
                    wood
                }
            ));
        }
        let log = Site { x: 1, y: 2, z: 0 };
        assert!(flora.deposit(
            log,
            crate::Deposit {
                kind: crate::DepositKind::DeadWood,
                organic: 4e-5,
                mineral: 3e-6,
                energy: 5e-4,
            }
        ));
        // Both boxes hold the one log, and it is the only dead wood in the world.
        let sc = flora.config().species(Species::Glowcap).clone();
        for site in [Site { x: 1, y: 2, z: 0 }, Site { x: 2, y: 2, z: 0 }] {
            let held = flora.view().dead_wood_in_box(&world.view(), site, &sc);
            assert!((held - 4e-5).abs() < 1e-18, "{site:?} sees {held}");
        }

        // One tick's worth of the moisture `drink` would have read: full, so the demands
        // are the rate's own. `feed` is the step under test and nothing else runs.
        let moisture = vec![
            Drink {
                moisture: 1.0,
                taken_m3: 0.0,
                saturated: 0.0,
                darkness: 0.0,
                available: 1.0,
                out_of_band: false,
            };
            2
        ];
        let out = feed(&mut flora, &world, &moisture, 1, BodyTime::Fixed(DT), &Active::all());

        assert_eq!(out.len(), 2);
        // A quarter and three quarters, in every currency.
        for (i, f) in [(0usize, 0.25), (1, 0.75)] {
            assert!(
                (out[i].taken.organic - f * 4e-5).abs() < 1e-20,
                "{i}: organic {:?}",
                out[i]
            );
            assert!(
                (out[i].taken.mineral - f * 3e-6).abs() < 1e-20,
                "{i}: mineral {:?}",
                out[i]
            );
            assert!(
                (out[i].taken.energy - f * 5e-4).abs() < 1e-18,
                "{i}: energy {:?}",
                out[i]
            );
        }
        // Three times the demand, three times the share, and nothing was created: the two
        // receipts sum to exactly what the log held.
        assert_eq!(out[0].taken.organic + out[1].taken.organic, 4e-5);
        assert_eq!(out[0].taken.mineral + out[1].taken.mineral, 3e-6);
        assert_eq!(out[0].taken.energy + out[1].taken.energy, 5e-4);
        let g = flora.view().ground_at(log).expect("the log's site").clone();
        assert_eq!(
            (g.dead_wood, g.dead_wood_mineral, g.dead_wood_energy),
            (0.0, 0.0, 0.0)
        );
        let uptake = flora.view().ledger.substrate_uptake[Species::Glowcap.index()];
        assert_eq!(uptake, 4e-5, "the diagnostic flux is the whole withdrawal");
    }

    /// The full O(n²) sweep the bucketed light replaced, verbatim: the reference
    /// [`light_per_stand`] must equal to the bit.
    fn light_full_sweep(flora: &mut Flora, world: &World) -> Vec<f64> {
        let Flora {
            config,
            stands,
            sky,
            ..
        } = flora;
        let view = world.view();
        let voxel_m = view.config.voxel_m;
        struct Shade {
            x: f64,
            z: f64,
            bottom: f64,
            top: f64,
            radius: f64,
            stock: f64,
            share: f64,
            depth: f64,
        }
        let crowns: Vec<Vec<Shade>> = stands
            .iter()
            .map(|s| {
                crate::layers_of(config, s, voxel_m)
                    .into_iter()
                    .filter(|l| l.kind.bears_foliage())
                    .map(|l| Shade {
                        x: s.site.x as f64,
                        z: s.site.z as f64,
                        bottom: l.band_v[0],
                        top: l.band_v[1],
                        radius: l.radius_v,
                        stock: l.stock,
                        share: l.share,
                        depth: l.optical_depth,
                    })
                    .collect()
            })
            .collect();
        let envelope: Vec<(f64, f64)> = crowns
            .iter()
            .map(|layers| {
                layers
                    .iter()
                    .fold((f64::NEG_INFINITY, 0.0f64), |(t, r), l| {
                        (t.max(l.top), r.max(l.radius))
                    })
            })
            .collect();
        let width = view.config.width as f64;
        let mut out = Vec::with_capacity(stands.len());
        for (i, stand) in stands.iter().enumerate() {
            let open = sky_at(sky, &view, stand.site);
            let mine = &crowns[i];
            let total: f64 = mine.iter().map(|l| l.stock).sum();
            let weight_by_stock = total > 0.0;
            let mut l = 0.0;
            let mut weighed = 0.0;
            for layer in mine {
                let w = if weight_by_stock {
                    layer.stock
                } else {
                    layer.share
                };
                if !(w > 0.0) {
                    continue;
                }
                let mut depth = 0.0;
                for (j, other) in crowns.iter().enumerate() {
                    // A fungus's exposure has its own face's plant over it (GLOWCAP-2).
                    let fungus = config.species(stand.species).trophic == Trophic::Saprotroph;
                    if j == i || (stands[j].site == stand.site && !fungus && !super::same_face_shades(&stands[j], stand)) {
                        continue;
                    }
                    let (top, radius) = envelope[j];
                    if top < layer.top {
                        continue;
                    }
                    let sx = wrapped_delta(other.first().map_or(0.0, |o| o.x), layer.x, width);
                    let sz = other.first().map_or(0.0, |o| o.z) - layer.z;
                    if sx * sx + sz * sz > radius * radius {
                        continue;
                    }
                    for above in other {
                        let f = crate::layers::shade_share([above.bottom, above.top], [layer.bottom, layer.top]);
                        if !(f > 0.0) {
                            continue;
                        }
                        let dx = wrapped_delta(above.x, layer.x, width);
                        let dz = above.z - layer.z;
                        if dx * dx + dz * dz > above.radius * above.radius {
                            continue;
                        }
                        depth += f * above.depth;
                    }
                }
                let here = open * (-depth).exp();
                l += w * here;
                weighed += w;
            }
            let l = if weighed > 0.0 { l / weighed } else { open };
            out.push(if config.species(stand.species).trophic == Trophic::Saprotroph {
                l
            } else {
                light_response(config.species(stand.species), l)
            });
        }
        out
    }

    /// A soil plain `width × depth` at 0.125 m with a ragged skyline, densely seeded with
    /// every species at keyed sizes between `alive_min` and `wood_max`.
    fn crowded(width: u32, depth: u32, fill: f64, seed: u64) -> (Flora, World) {
        crowded_on(width, depth, fill, seed, 2)
    }

    /// [`crowded`] with the soil `base` rows deep before its random top: a deep one puts
    /// the root boxes in several [`DRINK_BAND`]s.
    fn crowded_on(width: u32, depth: u32, fill: f64, seed: u64, base: u32) -> (Flora, World) {
        let voxel_m = 0.125;
        let mut world = World::empty(cubarium_voxel::Config {
            width,
            height: 40,
            depth,
            voxel_m,
            seed: 5,
            ..cubarium_voxel::Config::default()
        });
        let mut rng = Rng::keyed(99, seed, 0, 0);
        for z in 0..depth {
            for x in 0..width as i64 {
                let top = base + rng.below(4) as u32;
                for y in 1..=top {
                    let pore = 0.05 + 0.9 * rng.unit();
                    let cap = world.config().materials.pore_capacity(Material::Soil)
                        * world.config().voxel_volume();
                    world.apply(WorldCommand::AddWater {
                        x,
                        y,
                        z,
                        volume_m3: pore * cap,
                    });
                    world.apply(WorldCommand::SetMaterial {
                        x,
                        y,
                        z,
                        material: Material::Soil,
                    });
                }
            }
        }
        // The full sweep below reads each layer's own optical depth, porosity in: the law
        // before the light rule (2026-12-14), which this fixture keeps to test the buckets.
        let mut flora = Flora::new(FloraConfig { porous_crowns: true, ..FloraConfig::for_voxel_size(voxel_m) });
        for z in 0..depth {
            for x in 0..width as i64 {
                if rng.unit() >= fill {
                    continue;
                }
                let species = Species::ALL[rng.below(Species::ALL.len())];
                let sc = flora.config.species(species).clone();
                let wood = sc.alive_min + rng.unit() * (sc.wood_max - sc.alive_min);
                flora.apply(
                    &world,
                    crate::Command::Seed {
                        x,
                        z,
                        species,
                        wood,
                    },
                );
            }
        }
        (flora, world)
    }

    /// PLANT-SPREAD C: a slice's light, its shaders found through the crowns' reach index,
    /// is the whole layer's light on the slice's stands to the bit.
    #[test]
    fn a_slices_light_through_the_reach_index_is_the_whole_light() {
        let (mut flora, world) = crowded_on(48, 32, 0.7, 43, 2);
        flora.refresh_crowns(Some(&world));
        let whole = light_per_stand(&flora.config, &flora.stands, &mut flora.sky.clone(), &world, &[], &[], &[], 2, &Active::all(), &None, &flora.crowns).0;
        let map = crate::spread::SliceMap::new(5, 8, world.config().wrap());
        for k in 0..5 {
            let act = Active::slice(map.clone(), k);
            for crowns in [&flora.crowns, crate::CrownCache::none()] {
                let part = light_per_stand(&flora.config, &flora.stands, &mut flora.sky.clone(), &world, &[], &[], &[], 2, &act, &None, crowns).0;
                let mine = act.stands(&flora.stands);
                assert_eq!(part.len(), mine.len());
                for (&l, &i) in part.iter().zip(&mine) {
                    assert_eq!(l.to_bits(), whole[i as usize].to_bits(), "slice {k}, stand {i}");
                }
            }
        }
    }

    /// PLANT-SPREAD C: the crowns and reach index brought up by a step's splices are a full
    /// refresh's, whatever it removed, put back or grew in place, one edit or several
    /// composed; and a reader of the change list a few epochs behind gets the one edit
    /// that turns the list it read into the list now.
    #[test]
    fn spliced_crowns_are_a_full_refresh_and_the_log_composes_them() {
        let (mut flora, world) = crowded_on(40, 24, 0.7, 41, 2);
        let wrap = world.config().wrap();
        flora.refresh_crowns(Some(&world));
        assert!(flora.stands.len() > 300, "a crowded plain");
        let mut rng = Rng::keyed(7, 1, 0, 0);
        let reader = flora.view().touch_cursor();
        let read = flora.stands.to_vec();
        let mut edits = crate::spread::StandEdits::new(&Active::all(), &flora.stands);
        let mut epochs = 0;
        let mut birth_id = flora.ledger.births;
        for round in 0..24 {
            let n = flora.stands.len();
            let gone: Vec<usize> = (0..n).filter(|_| rng.unit() < 0.04).collect();
            let removed: Vec<Stand> = gone.iter().map(|&i| flora.stands[i]).collect();
            flora.stands.remove_at(&gone);
            edits.removed(&flora.stands, &gone);
            let grown: Vec<std::ops::Range<usize>> = (0..flora.stands.len()).filter(|_| rng.unit() < 0.05).map(|i| i..i + 1).collect();
            for r in &grown {
                flora.stands[r.start].wood *= 1.3;
            }
            edits.reread(grown);
            let back: Vec<Stand> = removed.into_iter().filter(|_| rng.unit() < 0.6).map(|mut s| {
                birth_id += 1;
                s.id = birth_id;
                // Some recruits change the occupied face in the same column.
                if birth_id % 2 == 0 { s.site.y ^= 1; }
                s.wood *= 0.8;
                s
            }).collect();
            let at = insert_sorted_at(&flora.config, &mut flora.stands, back);
            edits.inserted(&flora.stands, &at);
            // Every other round publishes, so two rounds' edits compose into one.
            if round % 2 == 1 {
                let (splices, structural) = edits.take();
                assert!(flora.crowns.refresh_spliced(&flora.config, &flora.stands, &splices, &structural, wrap, false), "round {round}");
                assert_eq!(flora.crowns_rebuild_diff(&world), None, "round {round}");
                epochs += 1;
            }
        }
        assert!(epochs > 3);
        let since = flora.view().touched_since(reader).expect("the log goes on across epochs");
        let splices = since.splices.expect("the list was edited");
        let now = &flora.stands;
        let replayed = splices.apply(&read, |_, r, out| out.extend(now.range(r).copied()));
        assert_eq!(replayed, now.to_vec(), "the composed splices turn the list read into the list now");
        assert!(splices.list().len() > 10, "many runs moved: {}", splices.list().len());
    }

    #[test]
    fn the_bucketed_light_is_the_full_sweep() {
        // A wide plain (buckets, the x seam), a narrow one (footprints wider than the
        // world), and a browsed one (layer stocks moved off their capacities).
        // The first plain holds over a thousand stands, so four threads split it.
        for (width, depth, fill, seed) in [(64, 24, 0.7, 1), (6, 5, 0.9, 2), (33, 9, 0.5, 3)] {
            let (mut flora, world) = crowded(width, depth, fill, seed);
            assert!(
                flora.stands.len() > (width * depth) as usize / 3,
                "a crowded plain"
            );
            if seed == 3 {
                let sites: Vec<Site> = flora.stands.iter().map(|s| s.site).step_by(2).collect();
                for site in sites {
                    let _ = flora.take_foliage(site, 0.01);
                }
            }
            let mut reference = flora.clone();
            let full = light_full_sweep(&mut reference, &world);
            for threads in [1, 4] {
                let bucketed = light_per_stand(&flora.config, &flora.stands, &mut flora.sky.clone(), &world, &[], &[], &[], threads, &Active::all(), &None, crate::CrownCache::none()).0;
                assert_eq!(bucketed, full, "{width}x{depth}, {threads} threads");
            }
            assert!(
                full.iter()
                    .any(|&l| l < 0.99 * full.iter().cloned().fold(0.0, f64::max))
            );
        }
    }

    /// The sorted sweep the scratch [`drink`] replaced, with one change: every voxel's bound
    /// is read off the world **before** anything is withdrawn, as the scratch drink reads it.
    /// With the soil buckets (WATER-TABLE (b)) the voxels of one bucket share its water, so a
    /// bound read after a neighbour's withdrawal would be another plan, not the same one.
    fn drink_sorted_sweep(flora: &mut Flora, world: &mut World) -> Vec<Drink> {
        let (stand_areas, _) = flora.transpiring_ground_m2(world.config());
        let mut out = vec![Drink::default(); flora.stands.len()];
        let mut wants: Vec<(usize, usize, f64)> = Vec::new();
        let before = world.clone();
        {
            let view = world.view();
            for (i, stand) in flora.stands.iter().enumerate() {
                let sc = flora.config.species(stand.species);
                let box_ = root_box(&view, stand.site, sc);
                // The cave damp a dark species reads, as the drink reads it: the fixture's
                // glowcaps meet it once the buckets have mixed their soil's fills.
                out[i].moisture = if sc.dark_sky_max > 0.0 {
                    let site = stand.site;
                    let darkness = sc.darkness(view.sky_visibility(site.x as i64, site.y, site.z));
                    sc.damp_available(mean_available(&view, &box_), darkness)
                        .map_or(0.0, |a| sc.moisture_at(a))
                } else {
                    moisture_of(&view, &box_, sc)
                };
                if sc.rootstock_after_s > 0.0 {
                    out[i].out_of_band = !in_water_band(&view, stand.site, sc);
                    if out[i].out_of_band {
                        out[i].moisture = 0.0;
                    }
                } else if sc.water_depth_min_m > 0.0
                    && standing_water_beside(&view, stand.site) < sc.water_depth_min_m
                {
                    out[i].moisture = 0.0;
                }
                out[i].saturated = saturated_fraction(&view, &box_, sc);
                let air = flora.config.transpiration_scale_of(&view);
                let demand = (sc.transpiration_m_per_s * stand_areas[i] * out[i].moisture * air * DT)
                    .max(0.0);
                if demand <= 0.0 || box_.is_empty() {
                    continue;
                }
                let stock: f64 = box_.iter().map(|&v| drinkable_m3(&view, v)).sum();
                if stock <= 0.0 {
                    continue;
                }
                for &v in box_.iter() {
                    let share = demand * drinkable_m3(&view, v) / stock;
                    if share > 0.0 {
                        wants.push((v, i, share));
                    }
                }
            }
        }
        wants.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
        // Every voxel's total and bound, ascending, then one batched withdrawal: the world
        // books a batch's sum once (SEEP-LEDGER), and so does the flora.
        let mut groups: Vec<(usize, usize, f64)> = Vec::new();
        let mut batch: Vec<(usize, f64)> = Vec::new();
        let mut at = 0;
        while at < wants.len() {
            let voxel = wants[at].0;
            let mut end = at;
            let mut total = 0.0;
            while end < wants.len() && wants[end].0 == voxel {
                total += wants[end].2;
                end += 1;
            }
            let volume = total.min(drinkable_m3(&before.view(), voxel));
            if volume > 0.0 {
                groups.push((at, end, total));
                batch.push((voxel, volume));
            }
            at = end;
        }
        let mut gave = Vec::new();
        world.withdraw_pores(&batch, &mut gave);
        let mut booked = 0.0;
        for (&(at, end, total), &accepted) in groups.iter().zip(&gave) {
            booked += accepted;
            for &(_, stand, want) in &wants[at..end] {
                out[stand].taken_m3 += split_proportional(accepted, want, total);
            }
        }
        flora.ledger.transpired_m3 += booked;
        out
    }

    #[test]
    fn sparse_drink_keeps_vine_and_field_bands_without_stands() {
        let world = World::empty(cubarium_voxel::Config {
            width: 32, depth: 32, height: 40, ..Default::default()
        });
        let flora = Flora::new(FloraConfig::for_voxel_size(world.config().voxel_m));
        let mut scratch = DrinkScratch::default();
        // Two requests in dry cells on either side of an untouched band.
        let vine = world.config().index(0, 1, 0);
        let field = world.config().index(0, 32, 0);
        scratch.vine_wants.push((vine as u32, 0, 0.25));
        scratch.field_wants.push((field as u32, 0, 0.5));
        drink_reads(&flora, &[], &[], &world, 2, &mut scratch, BodyTime::Fixed(DT), &Active::all());
        assert_eq!(scratch.cell[vine], [0.25, 0.0]);
        assert_eq!(scratch.cell[field], [0.5, 0.0]);
        assert!(scratch.cell.0[1].is_empty());
    }

    #[test]
    fn sparse_drink_matches_dense_totals_and_stand_takes() {
        for (width, depth, fill, base) in [(6, 5, 1.0, 4), (64, 24, 0.8, 30), (6, 5, 0.0, 4)] {
            let (mut flora, mut world) = crowded_on(width, depth, fill, 7, base);
            let mut reference = world.clone();
            let mut scratch = DrinkScratch::default();
            drink_reads(&flora, &flora.transpiring_ground_m2(world.config()).0, &[], &world, 4, &mut scratch, BodyTime::Fixed(DT), &Active::all());
            let mut memory = cubarium_voxel::memory::Report::default();
            cubarium_voxel::memory::HeapBytes::heap_bytes(&scratch, &mut memory, "drink");
            let bytes: usize = memory.rows.iter().filter(|(p, _)| p.starts_with("drink.cell"))
                .map(|(_, usage)| usage.allocated).sum();
            let cells = world.config().cells();
            println!("DRINK_BYTES cells={cells} fill={fill} before={} after={bytes}", cells * 16 + cells.div_ceil(64) * 8);
            if fill == 0.0 {
                assert_eq!(bytes, scratch.cell.0.capacity() * std::mem::size_of::<Vec<(usize, [f64; 2])>>());
            }
            // Old dense accumulation, independently indexed by world cell.
            let mut dense = vec![[0.0f64; 2]; world.config().cells()];
            let mut counts = vec![0usize; dense.len()];
            for chunk in scratch.chunks.iter().take(scratch.used) {
                for &(v, _, share) in chunk.bands.iter().flatten() {
                    dense[v as usize][0] += share;
                    counts[v as usize] += 1;
                }
            }
            let view = reference.view();
            let mut batch = Vec::new();
            for (v, total) in dense.iter_mut().enumerate() {
                if counts[v] != 0 {
                    total[1] = total[0].min(drinkable_m3(&view, v)).max(0.0);
                    assert_eq!(scratch.cell[v].map(f64::to_bits), total.map(f64::to_bits));
                    if total[1] > 0.0 { batch.push((v, total[1])); }
                }
            }
            if fill > 0.0 {
                assert!(counts.iter().any(|&n| n > 2), "many roots share a cell");
            }
            if base == 30 {
                assert!(scratch.cell.0.iter().filter(|b| !b.is_empty()).count() > 1);
            }
            let mut gave = Vec::new();
            reference.withdraw_pores(&batch, &mut gave);
            let mut booked = 0.0;
            for (&(v, _), &got) in batch.iter().zip(&gave) {
                dense[v][1] = got;
                booked += got;
            }
            let mut taken = vec![0.0f64; flora.stands.len()];
            for chunk in scratch.chunks.iter().take(scratch.used) {
                // A want names its stand by its place in the chunk.
                for &(v, k, want) in chunk.bands.iter().flatten() {
                    let [total, got] = dense[v as usize];
                    taken[chunk.ids[k as usize] as usize] += split_proportional(got, want, total);
                }
            }
            let before = flora.ledger.transpired_m3;
            let got = drink_settle(&mut flora, &mut Target::Now(&mut world), 4, &mut scratch);
            for (g, want) in got.iter().zip(taken) {
                assert_eq!(g.taken_m3.to_bits(), want.to_bits());
            }
            assert_eq!(flora.ledger.transpired_m3, before + booked);
            assert_eq!(world.view().ledger.transpiration_out, reference.view().ledger.transpiration_out);
            assert_eq!(world.view().soil(), reference.view().soil());
            assert!(scratch.cell.0.iter().all(Vec::is_empty));
        }
    }

    #[test]
    fn the_scratch_drink_is_the_sorted_sweep() {
        // The first plain holds over a thousand stands, so four threads split it.
        for (width, depth, fill, seed, threads) in [
            (64, 24, 0.7, 4, 4),
            (64, 24, 0.7, 4, 1),
            (6, 5, 0.9, 5, 1),
            (33, 9, 0.5, 6, 2),
        ] {
            let (mut flora, mut world) = crowded(width, depth, fill, seed);
            // The reference is the sweep as it was: root water before 2026-12-14 (the soil's
            // μ, species root boxes, the proportional split).
            (flora.config.income_follows_drink, flora.config.roots_grow, flora.config.bigger_drinks_first) = (false, false, false);
            let (mut ref_flora, mut ref_world) = (flora.clone(), world.clone());
            // Twice, so the second call runs on the scratch the first one left behind.
            for round in 0..2 {
                let got = drink(&mut flora, &mut Target::Now(&mut world), threads, DT);
                let want = drink_sorted_sweep(&mut ref_flora, &mut ref_world);
                assert_eq!(got.len(), want.len());
                assert!(want.iter().any(|d| d.taken_m3 > 0.0), "stands drank");
                for (g, w) in got.iter().zip(&want) {
                    assert_eq!((g.moisture, g.saturated), (w.moisture, w.saturated));
                    assert!(
                        (g.taken_m3 - w.taken_m3).abs() <= 1e-12 * w.taken_m3.abs(),
                        "round {round}: {} vs {}",
                        g.taken_m3,
                        w.taken_m3
                    );
                }
                assert_eq!(flora.ledger.transpired_m3, ref_flora.ledger.transpired_m3);
                assert_eq!(world.view().soil(), ref_world.view().soil(), "the same withdrawals");
                assert_eq!(
                    world.view().ledger.transpiration_out,
                    ref_world.view().ledger.transpiration_out
                );
            }
        }
    }

    /// The overlapped tick's plan, split over threads, is the one-thread plan: the same
    /// reads, the same per-voxel totals and caps, so the same withdrawals once settled.
    #[test]
    fn the_split_plan_is_the_serial_plan() {
        for (seed, threads) in [(21u64, 2usize), (22, 4)] {
            // Soil thirty rows deep: the root boxes span three bands.
            let (flora, world) = crowded_on(64, 24, 0.7, seed, 30);
            let bands: std::collections::BTreeSet<usize> = flora
                .stands
                .iter()
                .map(|s| {
                    world
                        .config()
                        .index(i64::from(s.site.x), s.site.y, s.site.z)
                        / DRINK_BAND
                })
                .collect();
            assert!(bands.len() >= 2, "the boxes span bands {bands:?}");
            assert!(
                flora.stands.len() >= 2 * MIN_CHUNK,
                "enough stands to split"
            );
            let (mut one, mut split) = (flora.clone(), flora.clone());
            let a = drink(&mut one, &mut Target::Planned(&world), 1, DT);
            let b = drink(&mut split, &mut Target::Planned(&world), threads, DT);
            assert!(a.iter().any(|d| d.taken_m3 > 0.0), "stands drank");
            for (x, y) in a.iter().zip(&b) {
                assert_eq!(
                    (x.moisture, x.saturated, x.taken_m3),
                    (y.moisture, y.saturated, y.taken_m3)
                );
            }
            let (mut wa, mut wb) = (world.clone(), world.clone());
            settle_drink(&mut one, &mut wa);
            settle_drink(&mut split, &mut wb);
            assert_eq!(
                wa.view().soil(),
                wb.view().soil(),
                "{threads} threads: the same withdrawals"
            );
            assert_eq!(one.ledger.transpired_m3, split.ledger.transpired_m3);
            assert_eq!(
                wa.view().ledger.transpiration_out,
                wb.view().ledger.transpiration_out
            );
        }
    }

    /// The sky read for every stand in one pass fills the cache with exactly the entries,
    /// in exactly the order, that one lookup per stand did — from empty and from a cache
    /// that already holds every other site.
    #[test]
    fn the_sky_pass_fills_the_cache_the_lookups_did() {
        let (flora, world) = crowded(64, 24, 0.7, 31);
        let view = world.view();
        let mut want = Vec::new();
        let open: Vec<f64> = flora
            .stands
            .iter()
            .map(|s| sky_at(&mut want, &view, s.site))
            .collect();
        for partial in [false, true] {
            let mut cache: Vec<(Site, f64)> = if partial {
                want.iter().copied().step_by(2).collect()
            } else {
                Vec::new()
            };
            let got = sky_all(&mut cache, &view, &flora.stands, 4);
            assert_eq!(got, open, "partial {partial}: the values");
            assert_eq!(cache, want, "partial {partial}: the cache");
        }
    }

    /// A crowded plain whose every stand's site holds a log and litter: about one stand in
    /// nine is a glowcap, and over a thousand stands in all, so four threads split the feed.
    fn crowded_with_dead_pools(seed: u64) -> (Flora, World) {
        let (mut flora, world) = crowded(64, 24, 0.7, seed);
        let sites: Vec<Site> = flora.stands.iter().map(|s| s.site).collect();
        let mut rng = Rng::keyed(98, seed, 0, 0);
        for site in sites {
            for kind in [crate::DepositKind::DeadWood, crate::DepositKind::Litter] {
                let organic = 1e-5 * (0.1 + rng.unit());
                assert!(flora.deposit(
                    site,
                    crate::Deposit {
                        kind,
                        organic,
                        mineral: 0.05 * organic,
                        energy: 10.0 * organic,
                    }
                ));
            }
        }
        (flora, world)
    }

    #[test]
    fn sliced_drink_and_growth_keep_stand_order_across_gaps() {
        let world = slab(16, 0.6);
        let mut flora = Flora::new(FloraConfig::default());
        let species = Species::Springturf;
        let sc = flora.config.species_mut(species);
        sc.transpiration_m_per_s = 0.001;
        sc.rooting_radius = 0;
        let wood = sc.wood_max;
        for x in 0..16 {
            let site = Site { x, y: 2, z: 0 };
            assert!(flora.apply(&world, crate::Command::SeedOnFace { site, species, wood }));
        }
        flora.tick += 1;
        let act = Active::slice(crate::spread::SliceMap::new(2, 1, world.config().wrap()), 0);
        let mine = act.stands(&flora.stands);
        let gap = mine.windows(2).find(|w| w[1] > w[0] + 1).expect("a gap between tiles");
        let daughter = gap[1] as usize;
        let parent = flora.stands[daughter - 1];
        assert!(!act.has(parent.site));
        flora.stands[daughter].support = Some(crate::Support {
            parent: parent.id, parent_site: parent.site, left_s: 100.0,
        });

        // The same demands on the whole step, with zero area outside the slice.
        let areas: Vec<_> = flora.stands.iter().map(|s| {
            if act.has(s.site) { (s.site.x + 1) as f64 / 16.0 } else { 0.0 }
        }).collect();
        let split = |act: &Active, areas: &[f64], threads| {
            let mut scratch = DrinkScratch::default();
            drink_reads(&flora, areas, &[], &world, threads, &mut scratch, BodyTime::Fixed(DT), act);
            drink_split(&flora, threads, &mut scratch, true).out
        };
        let full = split(&Active::all(), &areas, 1);
        let active: Vec<_> = mine.iter().map(|&i| areas[i as usize]).collect();
        let drink = with_test_pieces(false, 1, || split(&act, &active, 4));
        assert_eq!(drink.len(), mine.len());
        assert!(drink.iter().any(|d| d.taken_m3 > 0.0));
        for (&i, d) in mine.iter().zip(&drink) {
            assert_eq!(d.taken_m3, full[i as usize].taken_m3);
        }

        // A shaded daughter draws on a parent in a different slice.
        let mut light = active;
        light[mine.binary_search(&(daughter as u32)).unwrap()] = 0.0;
        let climate = Climate::of(&world, flora.config.upkeep_q10);
        support_runners(&mut flora, &light, &drink, climate, &act);
        assert!(flora.stands[daughter - 1].reserve < parent.reserve);
        let substrate = vec![Substrate::default(); mine.len()];
        with_test_pieces(false, 1, || grow(&mut flora, &world, &light, &[], climate, &drink, &substrate, 4, &act));
        assert_eq!(flora.stands.len(), full.len());
        for (m, &i) in mine.iter().enumerate() {
            let s = &flora.stands[i as usize];
            assert_eq!((s.light, s.water_m3), (light[m], full[i as usize].taken_m3));
        }
    }

    #[test]
    fn sliced_feed_matches_the_full_index_for_the_same_hungry_stands() {
        let (flora, world) = crowded_with_dead_pools(41);
        let map = crate::spread::SliceMap::new(3, 4, world.config().wrap());
        for k in 0..3 {
            let act = Active::slice(map.clone(), k);
            let drink: Vec<Drink> = flora.stands.iter().map(|s| Drink {
                moisture: if act.has(s.site) { 0.8 } else { 0.0 },
                ..Drink::default()
            }).collect();
            let mine = act.stands(&flora.stands);
            let active: Vec<_> = mine.iter().map(|&i| drink[i as usize]).collect();
            let full = feed_plan(&flora, &world, &drink, 1, BodyTime::Fixed(DT), &Active::all());
            let slice = with_test_pieces(false, 1, || {
                feed_plan(&flora, &world, &active, 4, BodyTime::Fixed(DT), &act)
            });
            assert!(!full.wants.is_empty());
            assert_eq!(slice.mine, mine);
            let claim = |w: &Want| (w.gi, w.pool, mine[w.rank] as usize, w.want);
            assert!(slice.wants.iter().map(claim).eq(full.wants.iter().map(|w| (w.gi, w.pool, w.rank, w.want))));
            let (mut a, mut b) = (flora.clone(), flora.clone());
            let all = feed_apply(&mut a, full);
            let got = feed_apply(&mut b, slice);
            assert_eq!(got.len(), mine.len());
            for (&i, result) in mine.iter().zip(got) {
                assert_eq!(result, all[i as usize], "slice {k}, stand {i}");
            }
            assert_eq!(a.ledger.substrate_uptake, b.ledger.substrate_uptake);
            assert_eq!(a.ledger.substrate_by_pool, b.ledger.substrate_by_pool);
        }
    }

    /// The feed's wants gathered over threads and filed by pool are the one-thread sorted
    /// wants: every fungus gets the same substrate, every pool gives up the same amount.
    #[test]
    fn the_split_feed_is_the_serial_feed() {
        for seed in [41u64, 42] {
            let (flora, world) = crowded_with_dead_pools(seed);
            let fungi = flora
                .stands
                .iter()
                .filter(|s| flora.config.species(s.species).trophic == Trophic::Saprotroph)
                .count();
            assert!(
                fungi > 20 && flora.stands.len() >= 2 * MIN_CHUNK,
                "{fungi} fungi"
            );
            let moisture: Vec<Drink> = (0..flora.stands.len())
                .map(|i| Drink {
                    moisture: 0.2 + 0.08 * (i % 10) as f64,
                    ..Drink::default()
                })
                .collect();
            let (mut one, mut split) = (flora.clone(), flora.clone());
            let a = feed(&mut one, &world, &moisture, 1, BodyTime::Fixed(DT), &Active::all());
            let b = feed(&mut split, &world, &moisture, 4, BodyTime::Fixed(DT), &Active::all());
            assert!(a.iter().any(|s| s.taken.organic > 0.0), "fungi fed");
            for (x, y) in a.iter().zip(&b) {
                assert_eq!(
                    (x.taken.organic, x.taken.mineral, x.taken.energy, x.gross),
                    (y.taken.organic, y.taken.mineral, y.taken.energy, y.gross)
                );
            }
            for (g, h) in one.ground.iter().zip(&split.ground) {
                assert_eq!(
                    (
                        g.dead_wood,
                        g.dead_wood_mineral,
                        g.dead_wood_energy,
                        g.litter
                    ),
                    (
                        h.dead_wood,
                        h.dead_wood_mineral,
                        h.dead_wood_energy,
                        h.litter
                    )
                );
            }
            assert_eq!(one.ledger.substrate_uptake, split.ledger.substrate_uptake);
        }
    }

    /// Growth split over threads is one-thread growth to the bit: every stand, every ground
    /// stock, every ledger line, and the same deaths — each stand's ledger lines are folded
    /// in stand order, in the order it booked them. Light, water and substrate vary by stand
    /// so every branch runs: rich and starving stands, fungi on logs, some dying.
    #[test]
    fn the_split_growth_is_the_serial_growth() {
        for (seed, threads) in [(51u64, 2usize), (52, 4)] {
            let (mut flora, world) = crowded_with_dead_pools(seed);
            flora.tick += 1;
            // Some sites with no ground yet, so the growth has slots to make.
            let bare: Vec<Site> = flora.stands.iter().map(|s| s.site).step_by(5).collect();
            flora.ground.retain(|g| !bare.contains(&g.site));
            let n = flora.stands.len();
            assert!(n >= 2 * MIN_CHUNK);
            // One stand in seven on the edge of death with nothing in reserve.
            for s in flora.stands.iter_mut().step_by(7) {
                let alive_min = flora.config.species(s.species).alive_min;
                s.wood = alive_min * (1.0 + 1e-9);
                s.reserve = 0.0;
            }
            let light: Vec<f64> = (0..n).map(|i| [0.0, 0.3, 1.0][i % 3]).collect();
            let drink: Vec<Drink> = (0..n)
                .map(|i| Drink {
                    moisture: [0.0, 0.5, 1.0, 0.9][i % 4],
                    taken_m3: 1e-9 * i as f64,
                    saturated: [0.0, 0.7][i % 2],
                    darkness: 0.0,
                    available: 1.0,
                    out_of_band: false,
                })
                .collect();
            let substrate = feed(&mut flora, &world, &drink, 1, BodyTime::Fixed(DT), &Active::all());
            let (mut one, mut split) = (flora.clone(), flora.clone());
            let climate = Climate {
                daylight: 1.0,
                upkeep: 1.0,
                night: 1.0,
                to_dawn_s: None,
                draw_key: 0,
                dt: DT,
            };
            grow(&mut one, &world, &light, &[], climate, &drink, &substrate, 1, &Active::all());
            grow(&mut split, &world, &light, &[], climate, &drink, &substrate, threads, &Active::all());
            assert!(one.stands.len() < n, "some stands died");
            assert_eq!(one.stands.len(), split.stands.len());
            for (a, b) in one.stands.iter().zip(&split.stands) {
                assert_eq!(
                    (
                        a.site,
                        a.wood,
                        a.foliage,
                        a.reserve,
                        a.mineral,
                        a.layer_stock
                    ),
                    (
                        b.site,
                        b.wood,
                        b.foliage,
                        b.reserve,
                        b.mineral,
                        b.layer_stock
                    )
                );
                assert_eq!(
                    (a.light, a.moisture, a.aeration_stress),
                    (b.light, b.moisture, b.aeration_stress)
                );
            }
            assert_eq!(one.ground.len(), split.ground.len());
            for (g, h) in one.ground.iter().zip(&split.ground) {
                assert_eq!(
                    (
                        g.site,
                        g.mineral,
                        g.litter,
                        g.litter_energy,
                        g.litter_mineral
                    ),
                    (
                        h.site,
                        h.mineral,
                        h.litter,
                        h.litter_energy,
                        h.litter_mineral
                    )
                );
                assert_eq!(
                    (
                        g.dead_wood,
                        g.dead_wood_mineral,
                        g.dead_wood_energy,
                        g.carrion
                    ),
                    (
                        h.dead_wood,
                        h.dead_wood_mineral,
                        h.dead_wood_energy,
                        h.carrion
                    )
                );
            }
            let (l, m) = (&one.ledger, &split.ledger);
            assert_eq!(
                (l.fixed_in, l.light_in, l.respired_out, l.heat_out),
                (m.fixed_in, m.light_in, m.respired_out, m.heat_out)
            );
            assert_eq!(format!("{l:?}"), format!("{m:?}"), "every ledger line");
        }
    }

    /// Drowning split over threads kills the same stands, booked the same way.
    #[test]
    fn the_split_drowning_is_the_serial_drowning() {
        let (flora, mut world) = crowded(64, 24, 0.7, 71);
        // Flood one column in three a cell deep over its face.
        let sites: Vec<Site> = flora.stands.iter().map(|s| s.site).step_by(3).collect();
        for s in sites {
            world.apply(WorldCommand::AddWater {
                x: i64::from(s.x),
                y: s.y + 1,
                z: s.z,
                volume_m3: world.config().voxel_volume(),
            });
        }
        let (mut one, mut split) = (flora.clone(), flora.clone());
        drown(&mut one, &world, 1, &Active::all());
        drown(&mut split, &world, 4, &Active::all());
        assert!(one.stands.len() < flora.stands.len(), "some drowned");
        let sites = |f: &Flora| f.stands.iter().map(|s| s.site).collect::<Vec<_>>();
        assert_eq!(sites(&one), sites(&split));
        assert_eq!(format!("{:?}", one.ledger), format!("{:?}", split.ledger));
        assert_eq!(format!("{:?}", one.ground), format!("{:?}", split.ground));
    }

    #[test]
    fn the_root_box_is_the_indexed_walk_across_the_seam() {
        for (width, depth, seed) in [(40, 14, 7), (6, 5, 8), (3, 4, 9)] {
            let (flora, world) = crowded(width, depth, 0.0, seed);
            let view = world.view();
            let c = view.config;
            let mut got = Vec::new();
            for species in Species::ALL {
                let sc = flora.config.species(species);
                for z in 0..depth {
                    for x in 0..width {
                        let Some(site) = crate::highest_support(&view, i64::from(x), z) else {
                            continue;
                        };
                        let span = sc.rooting_depth.min(site.y + 1);
                        let r = sc.rooting_radius as i64;
                        let mut want = Vec::new();
                        for dz in -r..=r {
                            let zz = site.z as i64 + dz;
                            if span == 0 || zz < 0 || zz >= c.depth as i64 {
                                continue;
                            }
                            for y in site.y + 1 - span..=site.y {
                                // Each column once: the whole ring from column 0 when the
                                // box is wider than the ring.
                                let cols: Vec<i64> = if 2 * r + 1 >= i64::from(c.width) {
                                    (0..i64::from(c.width)).collect()
                                } else {
                                    (-r..=r).map(|dx| site.x as i64 + dx).collect()
                                };
                                for x in cols {
                                    let i = c.index(x, y, zz as u32);
                                    if view.material[i] == Material::Soil {
                                        want.push(i);
                                    }
                                }
                            }
                        }
                        root_box_into(&view, site, sc, &mut got);
                        assert_eq!(got, want, "{species:?} at {site:?} on {width}x{depth}");
                    }
                }
            }
        }
    }

    #[test]
    fn settling_a_slice_visits_every_slab_and_rereads_the_changed_run() {
        use crate::FaceLayer::{Plant, Under};
        let config = FloraConfig::default();
        let world = slab(6, 0.6);
        let act = Active::slice(crate::spread::SliceMap::new(2, 0, world.config().wrap()), 0);
        // Two active slabs in one rank run, then one outside the slice.
        let before = [0, 2, 5].map(|x| {
            let site = Site { x, y: 2, z: 0 };
            let mut s = crate::seeds::newborn_stand(&config, site, Species::Springturf);
            s.place = Under;
            s
        });
        let mut stands = StandStore::from(before.to_vec());
        let mut edits = Some(crate::spread::StandEdits::new(&act, &stands));
        settle_places_in(&config, &mut stands, &mut FloraLedger::default(), &act, &mut edits);
        assert_eq!([stands[0].place, stands[1].place, stands[2].place], [Plant, Plant, Under]);
        let (reread, structural) = edits.unwrap().take();
        let replay = reread.apply(&before, |_, r, out| out.extend(stands.range(r).copied()));
        assert_eq!(replay, stands.to_vec());
        assert!(structural.list().is_empty());
    }

    #[test]
    fn one_compaction_and_one_merge_are_the_removes_and_inserts_they_replace() {
        let (flora, _) = crowded(24, 9, 0.8, 11);
        let all = flora.stands.to_vec();
        assert!(all.len() > 100);
        // Every third stand dies; the rest keep their order.
        let doomed: Vec<usize> = (0..all.len()).step_by(3).collect();
        let mut one_by_one = all.clone();
        for &i in doomed.iter().rev() {
            one_by_one.remove(i);
        }
        let mut compacted = flora.stands;
        compacted.remove_at(&doomed);
        assert_eq!(compacted.to_vec(), one_by_one);

        // The dead are born again, handed over out of order, in batches of one and many.
        let born: Vec<Stand> = doomed.iter().rev().map(|&i| all[i]).collect();
        let mut merged = compacted;
        insert_sorted(&flora.config, &mut merged, born[..1].to_vec());
        insert_sorted(&flora.config, &mut merged, born[1..].to_vec());
        assert_eq!(merged.to_vec(), all);
        insert_sorted(&flora.config, &mut merged, Vec::new());
        assert_eq!(merged.to_vec(), all);
    }

    #[test]
    fn the_ground_index_finds_what_the_binary_search_finds() {
        let (mut flora, world) = crowded(20, 7, 0.5, 12);
        // Ground on stand sites, plus litter dropped on sites with no stand.
        for (x, z) in [(0i64, 0u32), (19, 6), (7, 3), (7, 4)] {
            let site = crate::highest_support(&world.view(), x, z).expect("a face");
            ground_slot(&mut flora.ground, site);
        }
        let c = world.view().config;
        let index = GroundIndex::build(&flora.ground, c.width, c.depth);
        for x in 0..c.width + 1 {
            for z in 0..c.depth + 1 {
                for y in 0..c.height {
                    let site = Site { x, y, z };
                    assert_eq!(
                        index.get(site),
                        flora.ground.binary_search_by_key(&site, |g| g.site).ok(),
                        "{site:?}"
                    );
                }
            }
        }
    }
}

/// One tick of every stand's defence relaxing toward zero at its species' half-life.
fn decay_defences(flora: &mut Flora, act: &Active) {
    let mine = crate::spread::mine(act, &flora.spread_edits, &flora.stands);
    for i in mine {
        let stand = &mut flora.stands[i as usize];
        if !(stand.defence > 0.0) {
            continue;
        }
        let half = flora.config.species(stand.species).defence_half_life_s;
        if half > 0.0 {
            let dt = span_dt(flora.tick - stand.last_step_tick);
            stand.defence *= 0.5f64.powf(dt / half);
            if stand.defence < 1e-12 {
                stand.defence = 0.0;
            }
        }
    }
}

#[cfg(test)]
mod clock_tests {
    use super::*;

    /// A per-second decay converted for a step of `n` ticks is the per-tick one applied
    /// `n` times: the expected survivors after any span are the same at any step size.
    #[test]
    fn a_decay_share_over_n_ticks_is_the_per_tick_share_compounded() {
        for rate in [1e-6, 1e-3, 0.05, 2.0] {
            for n in [1u64, 2, 5, 20] {
                let coarse = 1.0 - decay_share(rate, span_dt(n));
                let fine = (1.0 - decay_share(rate, span_dt(1))).powi(n as i32);
                assert!((coarse - fine).abs() <= 1e-12 * fine.max(1e-300), "rate {rate}, n {n}: {coarse} vs {fine}");
            }
        }
        assert_eq!(decay_share(0.0, 1.0), 0.0);
        assert_eq!(decay_share(1.0, 0.0), 0.0);
    }

    /// Over a run, a periodic check is due in exactly as many coarse windows as there are
    /// ticks it falls on (for windows no longer than its period), and the film's steps
    /// add up to the seconds crossed.
    #[test]
    fn periodic_checks_fire_once_per_period_on_any_window() {
        let ticks = 3_000u64;
        for period in [1u64, 3, 7, 20, 600] {
            // Keys whose sum with the tick does not wrap within the run (a wrap breaks the
            // period for the per-tick check too, once in 2^64 ticks).
            for key in [0u64, 1, 5, 0x5EED_1234_5678_9ABC] {
                let per_tick = (1..=ticks).filter(|&t| due_in_window(key, t, 1, period)).count();
                for span in [1u64, 2, 5, 7] {
                    if span > period {
                        continue;
                    }
                    let windows = (1..=ticks / span)
                        .filter(|&k| due_in_window(key, k * span, span, period))
                        .count();
                    let last = ticks / span * span;
                    let per_tick_to_last = (1..=last).filter(|&t| due_in_window(key, t, 1, period)).count();
                    assert_eq!(windows, per_tick_to_last, "period {period} key {key} span {span}");
                }
                assert!(per_tick >= (ticks / period) as usize);
            }
        }
        for span in [1u64, 3, 5, 20, 45] {
            let total: u64 = (1..=600 / span).map(|k| crate::film::film_steps(k * span, span)).sum();
            assert_eq!(total, (600 / span * span) / crate::film::FILM_EVERY, "span {span}");
        }
    }
}

#[cfg(test)]
#[path = "seedling_reflush_tests.rs"]
mod seedling_reflush_tests;
#[cfg(test)]
#[path = "light_rule_tests.rs"]
mod light_rule_tests;

#[cfg(test)]
#[path = "root_water_tests.rs"]
mod root_water_tests;

#[cfg(test)]
#[path = "root_water_indep_tests.rs"]
mod root_water_indep_tests;

#[cfg(test)]
#[path = "step_sky_record_tests.rs"]
mod sky_record_tests;

cubarium_voxel::heap_struct!(DrinkSlot {0});
cubarium_voxel::heap_struct!(DrinkPlan {0});

/// Retained allocation capacities; observation only.
impl cubarium_voxel::memory::HeapBytes for DrinkScratch {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        use cubarium_voxel::memory::child;
        self.cell.0.heap_bytes(r, &child(p, "cell"));
        r.vec(&child(p, "vine_wants"), &self.vine_wants);
        r.vec(&child(p, "vine_box"), &self.vine_box);
        r.vec(&child(p, "vine_drinkable"), &self.vine_drinkable);
        r.vec(&child(p, "field_wants"), &self.field_wants);
        r.vec(&child(p, "field_ids"), &self.field_ids);
        r.vec(&child(p, "field_slots"), &self.field_slots);
        r.vec(&child(p, "field_got"), &self.field_got);
        r.vec(&child(p, "vine_ids"), &self.vine_ids);
        r.vec(&child(p, "short"), &self.short);
        r.vec(&child(p, "receipts"), &self.receipts);
        r.vec(&child(p, "batch"), &self.batch);
        r.vec(&child(p, "gave"), &self.gave);
        r.vec(&child(p, "bounded"), &self.bounded);
        r.vec(&child(p, "shared"), &self.shared);
        for band in &self.shared {
            r.vec(&child(p, "shared.items"), band);
        }
        self.chunks.heap_bytes(r, &child(p, "chunks"));
    }
}

/// Retained allocation capacities; observation only.
impl cubarium_voxel::memory::HeapBytes for DrinkChunk {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(p, "out"), &self.out);
        r.vec(&child(p, "ids"), &self.ids);
        r.vec(&child(p, "idents"), &self.idents);
        r.vec(&child(p, "drinkable"), &self.drinkable);
        r.vec(&child(p, "paid"), &self.paid);
        self.bands.heap_bytes(r, &child(p, "bands"));
        self.roots.heap_bytes(r, &child(p, "roots"));
    }
}

/// Retained allocation capacities; observation only.
impl cubarium_voxel::memory::HeapBytes for RootGeometry {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        use cubarium_voxel::memory::child;
        self.boxes.heap_bytes(r, &child(p, "boxes"));
    }
}

/// Retained allocation capacities; observation only.
impl cubarium_voxel::memory::HeapBytes for RootCoords {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(p, "cells"), &self.cells);
    }
}


#[cfg(test)]
mod torus_tests {
    use super::*;
    use cubarium_voxel::{fixture, Command as WorldCommand};

    fn soil_world(width: u32, depth: u32) -> World {
        let mut w = fixture::flat(fixture::torus(width, 12, depth), 0);
        for z in 0..depth {
            for x in 0..width {
                for y in 1..=2 {
                    let pore = 0.3 + 0.05 * f64::from((x + z + y) % 4);
                    let volume_m3 = pore * w.config().materials.pore_capacity(Material::Soil) * w.config().voxel_volume();
                    w.apply(WorldCommand::AddWater { x: i64::from(x), y, z, volume_m3 });
                    w.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
                }
            }
        }
        w
    }

    #[test]
    fn torus_root_boxes_cross_both_seams_and_never_count_a_cell_twice() {
        for (width, depth, radius) in [(7, 5, 1), (4, 4, 5)] {
            let world = soil_world(width, depth);
            let view = world.view();
            let site = Site { x: 0, y: 2, z: 0 };
            let mut config = FloraConfig::for_voxel_size(world.config().voxel_m);
            let sc = config.species_mut(Species::Bloomcrown);
            sc.rooting_depth = 2;
            sc.rooting_radius = radius;
            let stand = crate::seeds::newborn_stand(&config, site, Species::Bloomcrown);
            let sc = config.species(stand.species);
            let got = root_box(&view, site, sc);
            let mut want = Vec::new();
            for z in 0..depth {
                for y in 1..=2 {
                    for x in 0..width {
                        if x.min(width - x) <= radius && z.min(depth - z) <= radius {
                            want.push(world.config().index(i64::from(x), y, z));
                        }
                    }
                }
            }
            let mut unique = got.clone();
            unique.sort_unstable();
            want.sort_unstable();
            assert_eq!(unique, want);
            unique.dedup();
            assert_eq!(unique.len(), got.len());
            assert!(got.contains(&world.config().index(-1, 2, depth - 1)));
            let cached = RootCoords::new(&view, &stand, (sc.rooting_depth, sc.rooting_radius));
            assert_eq!(cached.cells, got);
            let (mut walked, mut water) = (Vec::new(), Vec::new());
            read_root_box(&view, site, 2, radius, sc.saturated_pore, &mut walked, &mut water);
            assert_eq!(walked, got);
            let mut access = Vec::new();
            crate::groundcover::root_access_into(&view, site, 2, radius, 0.5, &mut access);
            let mut accessed: Vec<_> = access.iter().map(|&(i, _)| i as usize).collect();
            accessed.sort_unstable();
            assert_eq!(accessed, unique);
            assert_eq!(access.iter().filter(|&&(_, w)| w == 1.0).count(), 2);
        }
    }

    #[test]
    fn torus_rolled_world_grows_the_same_stands_and_crown_coverage() {
        let mut a = soil_world(9, 7);
        let mut b = fixture::rolled(&a, 4, 3);
        // CORE's roll fixture carries terrain/free water, but not soil pore water.
        for z in 0..7 {
            for x in 0..9 {
                let (nx, nz) = a.config().wrap().step(x, z, 4, 3).unwrap();
                for y in 1..=2 {
                    let volume_m3 = a.view().pore_at(i64::from(x), y, z)
                        * a.config().materials.pore_capacity(Material::Soil) * a.config().voxel_volume();
                    b.apply(WorldCommand::SetMaterial { x: i64::from(nx), y, z: nz, material: Material::Air });
                    b.apply(WorldCommand::AddWater { x: i64::from(nx), y, z: nz, volume_m3 });
                    b.apply(WorldCommand::SetMaterial { x: i64::from(nx), y, z: nz, material: Material::Soil });
                }
            }
        }
        let mut config = FloraConfig::for_voxel_size(a.config().voxel_m);
        for species in Species::ALL {
            config.species_mut(species).propagule_rate = 0.0;
        }
        let mut fa = Flora::new(config.clone());
        let mut fb = Flora::new(config);
        let sites = [(0, 0, Species::Vaulttree), (0, 6, Species::Bloomcrown), (8, 0, Species::Bloomcrown)];
        for (x, z, species) in sites {
            let wood = if species == Species::Vaulttree { 0.6 } else { 0.12 };
            for (flora, world, dx, dz) in [(&mut fa, &a, 0, 0), (&mut fb, &b, 4, 3)] {
                let (x, z) = world.config().wrap().col(x + dx, z + dz).unwrap();
                assert!(flora.apply(world, crate::Command::SeedOnFace { site: Site { x, y: 2, z }, species, wood }));
            }
        }
        let initial: Vec<_> = fa.stands.iter().map(|s| s.wood).collect();
        for _ in 0..8 {
            fa.step(&mut a);
            fb.step(&mut b);
            for sa in &fa.stands {
                let (x, z) = a.config().wrap().step(sa.site.x, sa.site.z, 4, 3).unwrap();
                let sb = fb.stands.iter().find(|s| s.id == sa.id).unwrap();
                assert_eq!(sb.site, Site { x, y: sa.site.y, z });
                for (va, vb) in [(sa.wood, sb.wood), (sa.foliage, sb.foliage), (sa.reserve, sb.reserve), (sa.moisture, sb.moisture), (sa.light, sb.light)] {
                    assert!((va - vb).abs() < 1e-11, "stand {}: {va} vs {vb}", sa.id);
                }
            }
            for z in 0..7 {
                for x in 0..9 {
                    let (nx, nz) = a.config().wrap().col(x + 4, i64::from(z) + 3).unwrap();
                    let near = |flora: &Flora, x, z| {
                        let v = flora.view();
                        let mut ids: Vec<_> = v.stands_near(x, z, 9, 7).unwrap().map(|i| flora.stands[i as usize].id).collect();
                        ids.sort_unstable();
                        ids
                    };
                    assert_eq!(near(&fa, x, z), near(&fb, i64::from(nx), nz));
                }
            }
        }
        assert!(fa.stands.iter().zip(initial).any(|(s, w)| s.wood > w), "fixture must actually grow");
    }

    #[test]
    fn torus_sky_cone_invalidates_flora_across_z() {
        let mut world = soil_world(9, 7);
        let mut flora = Flora::new(FloraConfig::for_voxel_size(world.config().voxel_m));
        refresh_sky_cache(&mut flora, &world);
        let site = Site { x: 0, y: 2, z: 0 };
        let before = sky_at(&mut flora.sky, &world.view(), site);
        // Build a roof on the far side of the seam, in the face's sky cone.
        for x in -2..=2 {
            for y in 4..=7 {
                world.apply(WorldCommand::SetMaterial { x, y, z: 6, material: Material::Rock });
            }
        }
        refresh_sky_cache(&mut flora, &world);
        let cached = sky_at(&mut flora.sky, &world.view(), site);
        let fresh = world.view().sky_visibility(0, 2, 0);
        assert!(fresh < before, "fixture roof must change the sky");
        assert_eq!(cached, fresh);
    }
}

#[cfg(test)]
mod par_start_sky_tests {
    use super::merge_sky;
    use crate::Site;

    fn sites(n: u32, every: u32, from: u32) -> Vec<(Site, f64)> {
        (0..n).map(|i| (Site { x: (from + i * every) % 37, y: (from + i * every) / 37, z: i % 3 }, f64::from(i) * 0.5)).collect()
    }

    /// **Merging new sites into the sky cache gives the stable sort of the two**: none,
    /// one, several, before the first and past the last entry.
    #[test]
    fn merging_the_sky_is_sorting_the_concatenation() {
        let mut all = sites(400, 5, 1);
        all.sort_by_key(|e| e.0);
        all.dedup_by_key(|e| e.0);
        for pick in [0usize, 1, 2, 7, 50] {
            let (mut cache, mut fresh) = (Vec::new(), Vec::new());
            for (i, e) in all.iter().enumerate() {
                if pick > 0 && (i % 13 == 0 || i == all.len() - 1) && fresh.len() < pick {
                    fresh.push(*e);
                } else {
                    cache.push(*e);
                }
            }
            let mut want = cache.clone();
            want.extend(fresh.iter().copied());
            want.sort_by_key(|e| e.0);
            merge_sky(&mut cache, &fresh);
            assert_eq!(cache, want, "{pick} fresh");
        }
    }
}
