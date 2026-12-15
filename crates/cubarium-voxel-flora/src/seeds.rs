//! The seed bank and dispersal: steps 8 and 9 of the tick (`step.rs`'s module doc).
//!
//! # Whole seeds
//!
//! A bank holds **whole seeds**. A seed is one package — `alive_min / w_frac`, the
//! material a germination needs to build a stand at exactly `alive_min` of wood — and a
//! [`SeedCohort`] (one species, one arrival bin) holds a whole number of them: every
//! landing adds one package, attrition kills whole seeds and germination spends one.
//! The count is `organic / package`, rounded ([`seeds_in`]); the cohort keeps its organic
//! matter and mineral as sums, and a seed taken out of it takes `1 / n` of each.
//!
//! Before this a bank was a continuous amount: attrition took a fraction of it every tick,
//! so a lone package fell under one package the tick after it landed and could never
//! germinate, and a recruit needed two landings. A lone seed now waits for its gap.
//!
//! # The check wheel
//!
//! A banked site is tested — germination, then attrition and age — only on its own check,
//! once every [`FloraConfig::seed_check_s`] at a phase hashed from the site ([`check_phase`]), and
//! on the tick a shower ends ([`Flora::was_raining`] falling), when every bank is tested for
//! germination at once: the moisture cue. So the bank costs
//! `banked sites / period` site visits per tick, not a scan of every site, and
//! a bank that lasts hours is not a bank that costs hours of ticks.
//!
//! The wheel ([`Flora::bank_wheel`]) is derived state: one bucket of sites per phase,
//! rebuilt from the ground whenever it is missing (a decoded snapshot, a fixture). A site
//! joins its bucket when its bank goes from empty to banked; a site whose bank has gone —
//! spent, cleared, pruned — leaves at its next check.
//!
//! # Dispersal
//!
//! A donor's whole package is a **runner** (a daughter stand on a free neighbouring face
//! that passes the gates, with probability [`SpeciesConfig::clonal_share`]) or **one
//! seed**, landed by the species' [`Dispersal`] mode ([`landing`]).

use crate::step::BodyTime;
use crate::spread::Active;
use cubarium_voxel::{DT, VoxelView, World};
use rustc_hash::FxHashSet;

use crate::step::{
    DOMAIN_ATTRITION, DOMAIN_BURR, DOMAIN_BURR_HOLD, DOMAIN_CLONAL, DOMAIN_DISPERSAL, DOMAIN_GERMINATION,
    DOMAIN_FIELD_LANDING, DOMAIN_OVERTOP, DOMAIN_RUNNER, DOMAIN_SPORES, DOMAIN_WATER, DOMAIN_WIND, Establish, Rng, add_litter_cap, die,
    establishment_gates_with_sky, mix, provisioned_slot, pull_mineral, standing_water_beside, substrate_pools_in_box,
};
#[cfg(test)]
use crate::step::establishes;
use crate::{
    Burr, Carrier, CarrierMark, DeathCause, DeathRecord, DeliveryReceipt, Dispersal, FaceLayer, Flora,
    FloraConfig, FloraLedger, Gates, Ground, SeedCohort, Site, Species, SpeciesConfig, Stage, Stand, Via,
    find_stand, highest_support,
};

/// How many ticks apart a banked site's checks are: [`FloraConfig::seed_check_s`] in
/// whole ticks, at least one.
pub(crate) fn check_period(config: &FloraConfig) -> u64 {
    cubarium_voxel::ticks_at_least_one(config.seed_check_s)
}

/// **One seed**: `seed_mass` minimum packages, where the minimum is the seed-bank organic
/// matter a germination needs to build a stand at exactly `alive_min` of wood,
/// `alive_min / w_frac` — 0.05 at the base (a shrub's or a tree's seed is several of
/// them). Stated as a division guarded by the caller, never a tuned constant.
///
/// Zero for a species whose `w_frac` is zero, which can never germinate anything.
pub(crate) fn package_of(sc: &SpeciesConfig) -> f64 {
    let w_frac = sc.propagule_split[0];
    if w_frac > 0.0 {
        f64::from(sc.seed_mass.max(1)) * (sc.alive_min / w_frac)
    } else {
        0.0
    }
}

/// A bank's weight in the gap lottery: whole seeds **times seed mass**, so a
/// bank weighs what it cost — one seed four minimum packages big weighs what four minimum
/// seeds do.
pub(crate) fn lottery_weight(seeds: u64, sc: &SpeciesConfig) -> u64 {
    seeds.saturating_mul(u64::from(sc.seed_mass.max(1)))
}

/// Whether a seed comes up through the ground cover holding its site at this check: a
/// keyed draw under `chance` ([`SpeciesConfig::overtop_per_check`]), per site and tick.
/// Which covers a species may come up through at all is [`may_overtop`].
pub(crate) fn overtops(world_seed: u64, site_index: u64, tick: u64, chance: f64) -> bool {
    chance > 0.0
        && (chance >= 1.0
            || Rng::keyed(DOMAIN_OVERTOP, world_seed, site_index, tick).unit() < chance)
}

/// Whether `seedling`'s banked seed may come up through a `cover` stand at all: the cover
/// is a [`SpeciesConfig::ground_cover`], `seedling` has a positive
/// [`SpeciesConfig::overtop_per_check`], and its [`SpeciesConfig::overtop_covers`] is
/// empty (any ground cover, the woody rule) or names `cover`.
pub(crate) fn may_overtop(config: &FloraConfig, seedling: Species, cover: Species) -> bool {
    let sc = config.species(seedling);
    config.species(cover).ground_cover
        && sc.overtop_per_check > 0.0
        && (sc.overtop_covers.is_empty() || sc.overtop_covers.contains(&cover))
}

/// One site's record in an [`AttemptTrace`]: counts over the seed-bank checks at which
/// the traced species held at least one whole seed there (and the arms it lost).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attempts {
    /// Checks with a whole seed of the traced species banked.
    pub bank_checks: u32,
    /// ... at which a ground cover held the site that the species may not come up through.
    pub cover_forbidden: u32,
    /// ... at which its establishment gates failed (cover allowed or site bare).
    pub gate_fail: u32,
    /// ... at which they passed.
    pub gate_pass: u32,
    /// The failed checks split by the gate that shut — light (terrain sky, or night),
    /// moisture (the pore gate), saturation (the aeration ceiling) and flooding (standing
    /// water over the face) — each failing gate counted, so a check that failed two
    /// counts in both; `gate_other` is a failure none of the four explains.
    pub gate_light: u32,
    pub gate_moisture: u32,
    pub gate_saturation: u32,
    pub gate_flooding: u32,
    pub gate_other: u32,
    /// ... at which every gate passed but the canopy gate
    /// ([`SpeciesConfig::establish_light_margin`]): not counted in the five above.
    pub gate_canopy: u32,
    /// A draw was held with it among the candidates and another species won it.
    pub lottery_lost: u32,
    /// It won the lottery under a cover and lost the overtopping draw.
    pub draw_failed: u32,
    /// It won (and the draw, under a cover): the site armed for it.
    pub arms: u32,
    /// An arm for it that did not sprout at the next check (gates shut, the cover
    /// changed, the seed gone).
    pub arm_lost: u32,
    /// Births from seed on a bare site, and through a ground cover.
    pub births_bare: u32,
    pub births_through_cover: u32,
}

/// [`crate::Flora::trace_attempts`]'s record: one species, every site its seeds were
/// checked on.
#[derive(Clone, Debug)]
pub struct AttemptTrace {
    pub species: Species,
    pub sites: rustc_hash::FxHashMap<Site, Attempts>,
}

/// How many whole seeds a cohort holds: `organic / package`, rounded, so the ulps a sum
/// of packages collects never cost a seed. Zero for a species with no package.
pub(crate) fn seeds_in(c: &SeedCohort, package: f64) -> u64 {
    if package > 0.0 && c.organic > 0.0 {
        (c.organic / package).round() as u64
    } else {
        0
    }
}

/// The three stocks a funded newborn is built out of `organic` units of material: wood at
/// `w_frac` of it — **exactly** `alive_min` for a minimum package, more for a bigger seed
/// — foliage at the preset's `p_frac` of the material, and the remainder —
/// including every unit of floating-point difference — in the reserve.
///
/// A newborn whose wood was `w_frac · organic` could land an ulp under `alive_min` and
/// die on its first growth tick having been paid for in full. So a seed within a hair of the minimum package builds wood at the threshold itself, and the
/// rounding difference goes to the reserve, which feeds no income and no death test.
/// `wood + foliage + reserve` re-sums to `organic`, and every stock is non-negative by
/// construction.
pub(crate) fn newborn_stocks(sc: &SpeciesConfig, organic: f64) -> (f64, f64, f64) {
    let scaled = sc.propagule_split[0] * organic;
    let wood = if scaled > sc.alive_min * (1.0 + 1e-9) {
        scaled
    } else {
        sc.alive_min
    }
    .min(organic.max(0.0));
    let left = (organic - wood).max(0.0);
    let foliage = (sc.propagule_split[1] * organic).clamp(0.0, left);
    (wood, foliage, left - foliage)
}

/// Which species takes a gap, among the banks that can build a stand on it: a draw
/// weighted by each bank's [`lottery_weight`] — whole seeds times seed mass — from a stream keyed by the world's seed, the
/// site's voxel index and the tick. `None` when nothing qualifies.
///
/// A fixed enum order is not an ecological rule. The candidates are sorted
/// by species before the walk, so the caller's order cannot select the winner, and the
/// weights are integers, so there is no float comparison in the draw.
pub(crate) fn lottery(
    world_seed: u64,
    site_index: u64,
    tick: u64,
    candidates: &[(Species, u64)],
) -> Option<Species> {
    match candidates {
        [] => return None,
        [(one, _)] => return Some(*one),
        _ => {}
    }
    let mut sorted: Vec<(Species, u64)> = candidates.to_vec();
    sorted.sort_unstable_by_key(|&(species, _)| species);
    let total: u64 = sorted.iter().map(|&(_, w)| w).sum();
    if total == 0 {
        return None;
    }
    let mut draw =
        Rng::keyed(DOMAIN_GERMINATION, world_seed, site_index, tick).below(total as usize) as u64;
    for (species, weight) in sorted {
        if draw < weight {
            return Some(species);
        }
        draw -= weight;
    }
    None
}

/// Spend **one seed** of `species` from the oldest bin that holds one: `1 / n` of that
/// bin's organic matter and mineral, or the whole bin when it is the last seed in it, so
/// no float dust is left behind claiming to be a cohort. `None` when the bank holds no
/// whole seed of the species.
pub(crate) fn spend_seed(g: &mut Ground, species: Species, package: f64) -> Option<(f64, f64)> {
    let i = g
        .seeds
        .iter()
        .position(|c| c.species == species && seeds_in(c, package) >= 1)?;
    let n = seeds_in(&g.seeds[i], package);
    if n == 1 {
        let c = g.seeds.remove(i);
        return Some((c.organic, c.mineral));
    }
    let c = &mut g.seeds[i];
    let organic = c.organic / n as f64;
    let mineral = c.mineral / n as f64;
    c.organic -= organic;
    c.mineral -= mineral;
    Some((organic, mineral))
}

/// The width of one arrival bin in ticks: `seed_max_age_s / seed_cohorts_max`, **rounded
/// up**, at least one tick. Derived, not a knob of its own. Rounded up so that the bound
/// on the bank is exact: a lifetime of `life` ticks in bins of `ceil(life / n)` holds at
/// most `n + 1` live bins.
pub(crate) fn bin_ticks(sc: &SpeciesConfig) -> u64 {
    let ticks = sc.seed_max_age_s / sc.seed_cohorts_max.max(1) as f64 / DT;
    if ticks.is_finite() && ticks >= 1.0 {
        ticks.ceil() as u64
    } else {
        1
    }
}

/// The first tick of the bin that `tick` falls in.
pub(crate) fn bin_start(tick: u64, sc: &SpeciesConfig) -> u64 {
    let w = bin_ticks(sc);
    tick - tick % w
}

/// Land material on a site's bank, in the bin whose window covers `tick`: a bin already
/// there sums the organic matter and the mineral and keeps its start, and one that is not
/// is inserted. `seeds` stays sorted by species then `bin_start_tick`, oldest first.
pub(crate) fn add_cohort(
    g: &mut Ground,
    species: Species,
    organic: f64,
    mineral: f64,
    tick: u64,
    sc: &SpeciesConfig,
) {
    if organic <= 0.0 && mineral <= 0.0 {
        return;
    }
    // The latest landing, kept as state (nothing draws it since seed marks went).
    g.last_landing = Some((species, tick));
    let start = bin_start(tick, sc);
    match g
        .seeds
        .binary_search_by(|c| (c.species, c.bin_start_tick).cmp(&(species, start)))
    {
        Ok(i) => {
            g.seeds[i].organic += organic;
            g.seeds[i].mineral += mineral;
        }
        Err(i) => g.seeds.insert(
            i,
            SeedCohort {
                species,
                organic,
                mineral,
                bin_start_tick: start,
            },
        ),
    }
}

// ------------------------------------------------------------------- the check wheel

/// The phase of `site`'s check within a period of `period` ticks: a hash of the site, so
/// the checks of neighbouring sites are spread over the period rather than bunched on one
/// tick, and the same site is always checked on the same phase.
pub(crate) fn check_phase(site: Site, period: u64) -> u64 {
    let key = (u64::from(site.x) << 42) ^ (u64::from(site.y) << 21) ^ u64::from(site.z);
    mix(key ^ 0x5EED_BA4C_C4EC_4000) % period.max(1)
}

/// Rebuild the wheel from the ground if it is missing or its period changed.
fn ensure_wheel(flora: &mut Flora) {
    let period = check_period(&flora.config);
    if flora.bank_wheel.len() == period as usize {
        return;
    }
    let mut wheel = vec![crate::spread::SeedBucket::default(); period as usize];
    for g in &flora.ground {
        if banked(g) {
            wheel[check_phase(g.site, period) as usize].push(g.site);
        }
    }
    flora.bank_wheel = wheel;
}

/// **The lake bed** ([`World::lake_drain`]): the support faces under the lake at its high
/// water — each floor cell's voxel below it — as sorted voxel indices. Where a rootstock
/// species' runners lay rootstock its shoots cannot use yet
/// ([`SpeciesConfig::rootstock_depth_m`]). A cache of the world's floor list, rebuilt when
/// that list changes (its length or ends); not state.
#[derive(Clone, Default)]
pub(crate) struct LakeBed {
    key: (usize, Option<(u32, u32, u32)>, Option<(u32, u32, u32)>),
    faces: Vec<usize>,
}

/// A count, not the tens of thousands of faces a lake has.
impl std::fmt::Debug for LakeBed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "LakeBed({} faces)", self.faces.len())
    }
}

impl LakeBed {
    fn key_of(drain: &[(u32, u32, u32)]) -> (usize, Option<(u32, u32, u32)>, Option<(u32, u32, u32)>) {
        (drain.len(), drain.first().copied(), drain.last().copied())
    }

    pub(crate) fn of(world: &World) -> LakeBed {
        let c = world.config();
        let drain = world.lake_drain();
        let mut faces: Vec<usize> = drain
            .iter()
            .filter(|&&(_, y, z)| y > 0 && z < c.depth)
            .map(|&(x, y, z)| c.index(i64::from(x), y - 1, z))
            .collect();
        faces.sort_unstable();
        faces.dedup();
        LakeBed { key: Self::key_of(drain), faces }
    }

    /// A bed of these faces on `world`, kept as the world's own by [`ensure_bed`].
    #[cfg(test)]
    pub(crate) fn with_faces(world: &World, sites: &[Site]) -> LakeBed {
        let c = world.config();
        let mut faces: Vec<usize> = sites.iter().map(|s| c.index(i64::from(s.x), s.y, s.z)).collect();
        faces.sort_unstable();
        LakeBed { key: Self::key_of(world.lake_drain()), faces }
    }

    /// Whether `site` is a face of the lake bed.
    pub(crate) fn holds(&self, view: &VoxelView<'_>, site: Site) -> bool {
        let i = view.config.index(i64::from(site.x), site.y, site.z);
        self.faces.binary_search(&i).is_ok()
    }
}

/// Keep [`Flora::lake_bed`] for a layer with a rootstock species, and none for any other.
fn ensure_bed(flora: &mut Flora, world: &World) {
    if !Species::ALL.iter().any(|&s| flora.config.species(s).rootstock_after_s > 0.0) {
        flora.lake_bed = None;
        return;
    }
    let key = LakeBed::key_of(world.lake_drain());
    if flora.lake_bed.as_ref().is_none_or(|b| b.key != key) {
        flora.lake_bed = Some(LakeBed::of(world));
    }
}

/// **Where a runner lays rootstock** ([`SpeciesConfig::rootstock_depth_m`]): for a
/// rootstock species, a face of the lake bed outside its water band — dry mud, or water
/// too deep for its shoots — under no more than `rootstock_depth_m` of water. The
/// species' gates are not read: nothing comes up there until the water is right.
pub(crate) fn lays_rootstock(view: &VoxelView<'_>, bed: Option<&LakeBed>, site: Site, sc: &SpeciesConfig) -> bool {
    sc.rootstock_after_s > 0.0
        && bed.is_some_and(|b| b.holds(view, site))
        && !crate::step::in_water_band(view, site, sc)
        && view.water_depth_m(i64::from(site.x), site.y, site.z) <= sc.rootstock_depth_m
}

/// Whether a site's bank holds anything to check: stand seed or latticevine seed.
fn banked(g: &Ground) -> bool {
    !g.seeds.is_empty() || g.vine_seeds.is_some()
}

/// Put `site` on the wheel: a fixture that banks seeds by hand, or seeds an animal voids
/// ([`Flora::deposit_seeds`]). A site already on it
/// is deduplicated at its check.
pub(crate) fn schedule(flora: &mut Flora, site: Site) {
    ensure_wheel(flora);
    let period = check_period(&flora.config);
    flora.bank_wheel[check_phase(site, period) as usize].push(site);
}

// ------------------------------------------------------------------- 8. the seed bank

/// Step 8: the sites due this tick — and on a shower's last tick every banked site — hold
/// their germination lottery; then the due sites alone pay attrition and age.
///
/// Germination first, as before (`tests/life_cycle.rs`'s expiry boundary): a bin past its
/// `seed_max_age_s` at a check gets that check's lottery before it goes to litter.
///
/// A plant step of `span` ticks ([`FloraConfig::step_every`]) runs the checks of every
/// tick inside it, each on its own tick, so every banked site is still checked once per
/// period; the shower's end is read once per step.
///
/// A spread step (PLANT-SPREAD, [`crate::spread`]) checks only its slice's sites, each
/// still on its own tick of the window; the shower's end is the one the clock noted
/// ([`Flora::shower_end`]) when it falls inside this slice's window.
pub(crate) fn seed_bank(
    flora: &mut Flora,
    world: &World,
    span: u64,
    act: &Active,
    mut cols: Option<&mut crate::columns::StandColumns>,
    threads: usize,
) {
    let last = flora.tick;
    ensure_wheel(flora);
    let mut ahead = cubarium_voxel::voxel_spot!("seedbank.ahead", { Ahead::read(flora, world, span, act, cols.as_deref(), threads) });
    let flush = if act.is_all() {
        let view = world.view();
        let raining = view.is_raining();
        let flush = flora.was_raining && !raining;
        flora.was_raining = raining;
        flush
    } else {
        flora.shower_end.is_some_and(|t| t + span > last && t <= last)
    };
    let mut pending = PendingBirths::default();
    for t in last.saturating_sub(span) + 1..=last {
        seed_bank_at_with(flora, world, t, flush && t == last, act, cols.as_deref_mut(), ahead.as_mut(), &mut pending, threads);
    }
    pending.publish(flora, cols);
    #[cfg(feature = "profile")]
    if let Some(a) = &ahead {
        a.report();
    }
}

/// [`seed_bank`]'s checks due on tick `tick`, and every bank's lottery on `flush`.
#[cfg(test)]
fn seed_bank_at(flora: &mut Flora, world: &World, tick: u64, flush: bool, act: &Active) {
    let mut pending = PendingBirths::default();
    seed_bank_at_with(flora, world, tick, flush, act, None, None, &mut pending, 1);
    pending.publish(flora, None);
}

/// **PAR-FINISH: the seed bank's establishment verdicts, read ahead on the workers.**
///
/// A plant step runs the checks of each of its `span` ticks in turn (40 a step, a dozen sites
/// each), and nearly all their time is [`crate::step::establishes_with`]: a few
/// microseconds a call, too few calls a tick to share out. So before the first tick, every
/// verdict the step's due checks may ask for is read on the workers against the state the
/// seed bank starts from, and the checks take a verdict from here **only while nothing it
/// read has changed since**; otherwise they read it where they stand, as before.
///
/// What a verdict reads that the seed bank writes ([`crate::step::establishes_with`]):
/// - a photosynthetic species with a light margin ([`crate::step::canopy_pays`]): the stands
///   within [`crate::step::shade_reach`] columns of the site (any height), and the site's
///   soluble mineral;
/// - a saprotroph ([`crate::step::substrate_pools_in_box`]): the dead wood and litter of the
///   ground within its `rooting_radius` columns;
/// - nothing else the seed bank writes (the gates read the world; the sky cache only ever
///   gains the same value for a site).
///
/// What the seed bank writes: births and overtoppings add and remove stands (`stand_dirty`);
/// an overtopped cover's death, attrition's litter, an expired or germinated vine lot change
/// a site's ground (`ground_dirty`); a death whose wood falls along a line ends the read-ahead
/// for the rest of the step (`spent`). Each is noted where it happens, and a verdict with a
/// noted change within its reach (with a column's margin) is read again. A verdict taken
/// from here makes the sky cache entry the call would have made.
pub(crate) struct Ahead {
    /// `(site, species)` ascending, its verdict and the site's sky visibility.
    verdicts: Vec<((Site, Species), Establish, f64)>,
    stand_dirty: Vec<Site>,
    ground_dirty: Vec<Site>,
    spent: bool,
    shade: i64,
    wrap: cubarium_voxel::Wrap,
    used: u64,
    stale: u64,
}

/// The fewest due sites worth reading ahead for (a site is a verdict or three of a few
/// microseconds each).
const AHEAD_FLOOR: usize = 16;
/// The fewest due sites a worker reads the verdicts of.
const AHEAD_PIECE: usize = 2;

/// The bank's whole seeds that could ask for an establishment verdict, once per
/// species. A field cell may still be bare on its draw, so only stands exclude seeds.
fn possible_seedlings<'a>(
    config: &'a FloraConfig,
    stands: &'a crate::StandStore,
    g: &'a Ground,
    daylight: f64,
    cols: Option<&'a crate::columns::StandColumns>,
) -> impl Iterator<Item = Species> + 'a {
    g.seeds.chunk_by(|a, b| a.species == b.species).filter_map(move |bins| {
        let species = bins[0].species;
        let sc = config.species(species);
        let package = package_of(sc);
        if crate::groundcover::in_field(config, species)
            || (sc.trophic == crate::Trophic::Photo && daylight <= 0.0)
            || !bins.iter().any(|c| seeds_in(c, package) > 0)
        {
            return None;
        }
        let place = config.face_layer(species);
        let held = |layer| crate::columns::find(cols, config, stands, g.site, layer);
        if place == FaceLayer::Plant && held(FaceLayer::Under).is_some()
            || held(place).is_some_and(|i| !may_overtop(config, species, stands[i].species))
        {
            return None;
        }
        Some(species)
    })
}

impl Ahead {
    #[cfg(feature = "profile")]
    fn report(&self) {
        use cubarium_voxel::profile::spot::count;
        count("seedbank.ahead.read", self.verdicts.len() as u64);
        count("seedbank.ahead.used", self.used);
        count("seedbank.ahead.stale", self.stale);
    }

    fn enabled(flora: &Flora, threads: usize) -> bool {
        threads > 1 && flora.attempts.is_none() && !crate::step::serial_reference()
    }

    /// The verdicts the due checks of the step's `span` ticks may ask for: each due site's
    /// banked species, but for a place held by a stand that keeps every seed out, and the
    /// photosynthetic ones at night (refused before they read anything). `None` with too few,
    /// under a trace, or in the tests' serial reference.
    fn read(
        flora: &Flora,
        world: &World,
        span: u64,
        act: &Active,
        cols: Option<&crate::columns::StandColumns>,
        threads: usize,
    ) -> Option<Ahead> {
        if !Self::enabled(flora, threads) {
            return None;
        }
        let Flora { config, ground, bank_wheel, .. } = flora;
        let period = check_period(config);
        let last = flora.tick;
        let mut sites: Vec<Site> = Vec::new();
        let mut seen_slots: Vec<usize> = Vec::new();
        for t in last.saturating_sub(span) + 1..=last {
            let slot = (t % period) as usize;
            if seen_slots.contains(&slot) {
                continue;
            }
            seen_slots.push(slot);
            bank_wheel[slot].peek_due(act, &mut sites);
        }
        sites.sort_unstable();
        sites.dedup();
        Self::read_sites(flora, world, cols, threads, sites.len(), |i| {
            ground.binary_search_by_key(&sites[i], |g| g.site).ok()
        })
    }

    // The wheel names sites, whereas the rain-end sweep already has their ground indices.
    fn read_sites(
        flora: &Flora,
        world: &World,
        cols: Option<&crate::columns::StandColumns>,
        threads: usize,
        n: usize,
        ground_index: impl Fn(usize) -> Option<usize> + Sync,
    ) -> Option<Ahead> {
        if n == 0 || n < crate::step::chunk_floor(AHEAD_FLOOR) {
            return None;
        }
        let Flora { config, stands, ground, sky, .. } = flora;
        let view = world.view();
        let daylight = world.life_daylight();
        // Each site's asks and their verdicts, a piece of the sites a task.
        let read = |range: std::ops::Range<usize>| -> Vec<((Site, Species), Establish, f64)> {
            let mut out = Vec::new();
            let mut one: Vec<(Site, f64)> = Vec::with_capacity(1);
            for gi in range.filter_map(&ground_index) {
                let g = &ground[gi];
                let site = g.site;
                let mut vis = None;
                for species in possible_seedlings(config, stands, g, daylight, cols) {
                    let v = *vis.get_or_insert_with(|| {
                        sky.binary_search_by_key(&site, |&(s, _)| s)
                            .map_or_else(|_| view.sky_visibility(i64::from(site.x), site.y, site.z), |i| sky[i].1)
                    });
                    one.clear();
                    one.push((site, v));
                    let verdict = crate::step::establishes_with(&view, &mut one, ground, stands, config, site, species, daylight, cols);
                    out.push(((site, species), verdict, v));
                }
            }
            out
        };
        let mut verdicts: Vec<((Site, Species), Establish, f64)> =
            crate::step::for_pieces(n, threads, AHEAD_PIECE, 8, read).concat();
        verdicts.sort_by_key(|e| e.0);
        Some(Ahead {
            verdicts,
            stand_dirty: Vec::new(),
            ground_dirty: Vec::new(),
            spent: false,
            shade: crate::step::shade_reach(config, view.config.voxel_m),
            wrap: view.config.wrap(),
            used: 0,
            stale: 0,
        })
    }

    /// Whether `b` lies within `r` columns of `a` on both axes, a column's margin added.
    fn near(&self, a: Site, b: Site, r: i64) -> bool {
        let r = r + 1;
        self.wrap.dx(i64::from(a.x), i64::from(b.x)).abs() <= r && self.wrap.dz(i64::from(a.z), i64::from(b.z)).abs() <= r
    }

    /// The verdict for `species` at `site` and the site's sky, when it was read ahead and
    /// nothing it read has changed since.
    fn verdict(&mut self, config: &FloraConfig, site: Site, species: Species) -> Option<(Establish, f64)> {
        if self.spent {
            return None;
        }
        let i = self.verdicts.binary_search_by_key(&(site, species), |e| e.0).ok()?;
        let sc = config.species(species);
        let mut fresh = true;
        if sc.trophic == crate::Trophic::Photo && sc.establish_light_margin > 0.0 {
            fresh &= !self.ground_dirty.contains(&site);
            fresh &= !self.stand_dirty.iter().any(|&d| self.near(site, d, self.shade));
        }
        if sc.trophic == crate::Trophic::Saprotroph {
            let r = i64::from(sc.rooting_radius);
            fresh &= !self.ground_dirty.iter().any(|&d| self.near(site, d, r));
        }
        if !fresh {
            self.stale += 1;
            #[cfg(test)]
            crate::step::finish_count(crate::step::FinishCount::AheadStale, 1);
            return None;
        }
        self.used += 1;
        #[cfg(test)]
        crate::step::finish_count(crate::step::FinishCount::AheadUsed, 1);
        let (_, v, vis) = self.verdicts[i];
        Some((v, vis))
    }

    fn stands_moved(&mut self, site: Site) {
        self.stand_dirty.push(site);
    }

    fn ground_moved(&mut self, site: Site) {
        self.ground_dirty.push(site);
    }
}

/// A site's (dead wood, litter, mineral), bit for bit: what [`Ahead`] notes a change of.
fn ground_read(g: &Ground) -> [u64; 3] {
    [g.dead_wood.to_bits(), g.litter.to_bits(), g.mineral.to_bits()]
}

/// Only the physical edits of the sorted list wait. Each slot still books its draws,
/// deaths (including fallen wood), seed payments, ids and read-ahead invalidations in order.
/// A removed cover and its replacement always share a site, so `born` covers both edits.
#[derive(Default)]
struct PendingBirths {
    born: Vec<Stand>,
    gone: Vec<usize>,
    footprints: Vec<(Site, f64, f64)>, // site, widest foliage radius, highest foliage top
}

impl PendingBirths {
    fn push(&mut self, config: &FloraConfig, stands: &crate::StandStore, voxel_m: f64, birth: Stand) {
        // One conservative cylinder per edit, including a cover that may die
        // or swap places. The widest and highest layers need not be the same.
        let old = stands.view().at_site(birth.site).1;
        let (radius, top) = old.iter().chain([&birth])
            .flat_map(|s| crate::layer_iter(config, s, voxel_m))
            .filter(|layer| layer.kind.bears_foliage())
            .fold((0.0_f64, f64::NEG_INFINITY), |(r, h), layer| {
                (r.max(layer.radius_v), h.max(layer.band_v[1]))
            });
        self.footprints.push((birth.site, radius, top));
        self.born.push(birth);
    }

    /// Publish before a later slot can see any changed face. Occupancy reads only the
    /// face itself. The only other stand read is the canopy gate, through the wrapped
    /// window of `canopy_light_with`. Sky, substrate, ageing and vines read no stands.
    fn visible_to(
        &self, flora: &Flora, view: &VoxelView<'_>, due: &[usize], daylight: f64,
        cols: Option<&crate::columns::StandColumns>,
    ) -> bool {
        let wrap = view.config.wrap().metres(1.0);
        let column = |s: Site| (f64::from(s.x), f64::from(s.z));
        due.iter().any(|&gi| {
            let g = &flora.ground[gi];
            let mut highest = f64::NEG_INFINITY;
            for &(site, radius, top) in &self.footprints {
                if site == g.site {
                    return true;
                }
                // Reject distant columns before computing wrapped disc distances.
                if top > highest && columns_within(view.config, site, g.site, radius as i64)
                    && wrap.dist2(column(site), column(g.site)) <= radius * radius
                {
                    highest = top;
                }
            }
            if highest == f64::NEG_INFINITY {
                return false;
            }
            // shade_share permits equal tops. Check each possible receiver only
            // once, even when several pending plants reach the column.
            possible_seedlings(&flora.config, &flora.stands, g, daylight, cols).any(|species| {
                let sc = flora.config.species(species);
                sc.trophic == crate::Trophic::Photo && sc.establish_light_margin > 0.0
                    && crate::layer_iter(&flora.config, &newborn_stand(&flora.config, g.site, species), view.config.voxel_m)
                        .any(|l| l.kind.bears_foliage() && l.band_v[1] <= highest)
            })
        })
    }

    fn publish(&mut self, flora: &mut Flora, cols: Option<&mut crate::columns::StandColumns>) {
        if self.born.is_empty() {
            return;
        }
        #[cfg(feature = "profile")]
        use cubarium_voxel::profile::spot::count;
        #[cfg(feature = "profile")]
        let _insert = cubarium_voxel::profile::spot::start("germ.insert");
        let Flora { config, stands, ledger, spread_edits: edits, .. } = flora;
        let dirty_before = edits.as_ref().map_or(0, |e| e.dirty.len());
        let born = std::mem::take(&mut self.born);
        let gone = &mut self.gone;
        if !gone.is_empty() {
            let _shifted = cubarium_voxel::voxel_spot!("germ.compact", {
                gone.sort_unstable();
                stands.remove_at(gone)
            });
            #[cfg(feature = "profile")]
            {
                count("germ.compact.rows", _shifted as u64);
                if let Some(e) = edits.as_ref() {
                    count("germ.remap.refs", e.mine.len() as u64);
                }
            }
            cubarium_voxel::voxel_spot!("germ.remap", { crate::spread::removed(edits, stands, gone) });
            gone.clear();
        }
        let sites: Vec<Site> = self.footprints.drain(..).map(|(site, ..)| site).collect();
        let at = cubarium_voxel::voxel_spot!(if born.len() == 1 { "germ.single" } else { "germ.merge" }, {
            crate::step::insert_sorted_at(config, stands, born)
        });
        #[cfg(feature = "profile")]
        {
            let rows = stands.shifted_by_births(&at);
            count(if at.len() == 1 { "germ.single.rows" } else { "germ.merge.rows" }, rows as u64);
            count("germ.newborns", at.len() as u64);
            if let Some(e) = edits.as_ref() {
                count("germ.remap.refs", e.mine.len() as u64);
            }
        }
        cubarium_voxel::voxel_spot!("germ.remap", { crate::spread::inserted(edits, stands, &at) });
        // A recruit taller than its cover at birth (a short mat) holds the face at once.
        cubarium_voxel::voxel_spot!("germ.settle", {
            crate::step::settle_places_at(config, stands, ledger, &sites, edits)
        });
        if let Some(c) = cols {
            cubarium_voxel::voxel_spot!("germ.repair", {
                let mut xs: Vec<u32> = sites.iter().map(|s| s.x).collect();
                c.repair(stands, &mut xs);
                // A removed cover and its replacement share a site. These
                // slabs are current, so the next slice can skip the much
                // wider ranges between surviving neighbours of each cover.
                if let Some(e) = edits {
                    e.dirty.truncate(dirty_before);
                }
                #[cfg(feature = "profile")]
                count("germ.repair.slabs", xs.len() as u64);
            });
        }
    }
}

/// [`seed_bank_at`] through the step's column index, when there is one.
#[allow(clippy::too_many_arguments)]
fn seed_bank_at_with(
    flora: &mut Flora,
    world: &World,
    tick: u64,
    flush: bool,
    act: &Active,
    mut cols: Option<&mut crate::columns::StandColumns>,
    mut ahead: Option<&mut Ahead>,
    pending: &mut PendingBirths,
    threads: usize,
) {
    ensure_wheel(flora);
    let view = world.view();
    let ground = &mut flora.ground;
    let world_seed = view.config.seed;
    let period = check_period(&flora.config);
    let slot = (tick % period) as usize;
    let daylight = world.life_daylight();

    // The due sites, as ground indices in site order. A site whose bank has gone leaves
    // the wheel here, and its arm with it: an arm is a seed's, and a seed landing later
    // must win its own draw.
    cubarium_voxel::voxel_seq!(spots, "seedbank.due");
    let mut due_sites = flora.bank_wheel[slot].take_due(act);
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::add(cubarium_voxel::profile::Count::SeedSitesDue, due_sites.len() as u64);
    due_sites.sort_unstable();
    due_sites.dedup();
    let mut due: Vec<usize> = Vec::with_capacity(due_sites.len());
    due_sites.retain(|&site| {
        if let Ok(gi) = ground.binary_search_by_key(&site, |g| g.site) {
            if banked(&ground[gi]) {
                due.push(gi);
                return true;
            }
            ground[gi].sprouting = None;
            ground[gi].sprouting_fungus = None;
        }
        false
    });
    let ground_len = ground.len();

    cubarium_voxel::voxel_seq_next!(spots, "seedbank.germinate");
    if !pending.born.is_empty() && (flush || pending.visible_to(flora, &view, &due, daylight, cols.as_deref())) {
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::spot::count(if flush { "germ.force.rain" } else { "germ.force.visible" }, 1);
        pending.publish(flora, cols.as_deref_mut());
    }
    let every;
    let tested = if flush {
        every = flora.ground_slices
            .members(act, &flora.ground)
            .into_iter()
            .map(|gi| gi as usize)
            .filter(|&gi| !flora.ground[gi].seeds.is_empty())
            .collect::<Vec<_>>();
        &every
    } else {
        &due
    };
    // The shower ends on the last draw. Every bank in the slice gets a
    // chance, including sites outside this step's wheel slots. Read their
    // gates together *after* the earlier births and litter are visible.
    // Germination still draws all winners in order before applying any.
    let mut rain = if flush && Ahead::enabled(flora, threads) {
        cubarium_voxel::voxel_spot!("seedbank.rain_read", {
            Ahead::read_sites(flora, world, cols.as_deref(), threads, tested.len(), |i| Some(tested[i]))
        })
    } else {
        None
    };
    germinate(
        &flora.config, tick, flora.tick, world_seed, &view, &flora.stands, &mut flora.ground,
        &mut flora.ledger, &mut flora.sky, tested, daylight, flora.attempts.as_deref_mut(),
        &mut flora.death_log, &flora.field, pending, cols.as_deref(), rain.as_mut().or(ahead.as_deref_mut()),
    );
    #[cfg(feature = "profile")]
    if let Some(a) = &rain {
        a.report();
    }
    if crate::step::serial_reference() {
        pending.publish(flora, cols);
    }
    cubarium_voxel::voxel_seq_next!(spots, "seedbank.age");
    let Flora { config, ground, ledger, .. } = flora;
    // A falling cover can add ground along its log. The sites already drawn
    // still own the ageing, vine checks and next turn, even if their rows moved.
    if ground.len() != ground_len {
        for (gi, site) in due.iter_mut().zip(due_sites) {
            *gi = ground.binary_search_by_key(&site, |g| g.site)
                .expect("germination adds ground without removing a due site");
        }
    }
    for &gi in &due {
        let was = ground_read(&ground[gi]);
        age_bank(
            config,
            &view,
            world_seed,
            tick,
            period,
            &mut ground[gi],
            ledger,
        );
        if let Some(a) = ahead.as_deref_mut()
            && ground_read(&ground[gi]) != was
        {
            a.ground_moved(ground[gi].site);
        }
    }
    // Latticevine seed (roster mechanics fix 3), by the stand seeds' rule: at its check a
    // lot past its dormancy falls to litter, else it comes up where a vine can root.
    let vine_due: Vec<Site> = due
        .iter()
        .filter(|&&gi| ground[gi].vine_seeds.is_some())
        .map(|&gi| ground[gi].site)
        .collect();
    let (vc_age, vc_e) = (config.latticevine.seed_max_age_s, config.latticevine.energy_density);
    for &site in &vine_due {
        let Ok(gi) = ground.binary_search_by_key(&site, |g| g.site) else {
            continue;
        };
        let g = &mut ground[gi];
        let Some(lot) = g.vine_seeds else {
            continue;
        };
        if tick.saturating_sub(lot.landed_tick) as f64 * DT > vc_age {
            g.vine_seeds = None;
            add_litter_cap(config.litter_energy_cap, g, lot.organic, lot.mineral, vc_e * lot.organic, ledger);
        }
    }
    for site in vine_due {
        if let Some(a) = ahead.as_deref_mut() {
            a.ground_moved(site);
        }
        flora.germinate_vine_seed(world, site);
    }
    let Flora { ground, bank_wheel, .. } = flora;
    let bucket = &mut bank_wheel[slot];
    for &gi in &due {
        if banked(&ground[gi]) {
            bucket.push(ground[gi].site);
        }
    }
}

/// The germination lottery on each tested site: among the species with at least one whole
/// seed there that pass the predicate, weighted by [`lottery_weight`]; the winner spends
/// one. Drawn in a read-only pass first — a saprotroph's gate reads other sites' dead
/// wood — and spent after.
///
/// **A site held by a ground cover** is not closed: its lottery is among the banks that
/// [`may_overtop`] that cover — a positive [`SpeciesConfig::overtop_per_check`] and a
/// [`SpeciesConfig::overtop_covers`] that allows it (empty: any cover, the woody rule) —
/// whose gates pass as if the site were free, and the winner then needs its own
/// per-check draw ([`overtops`]). Under the arming rule the draw is taken at the arming
/// check and the arm survives the cover; at the next check the seedling comes up if its
/// gates still pass **and the cover then holding the site is still one it may take** (the
/// candidates are rebuilt against the occupant at every check). The replacement itself is
/// guarded once more by the occupant the check read. Then the cover dies an *overtopped*
/// death — the ordinary §4.7 death, its wood to dead wood and the rest to litter, counted
/// under its pair in [`FloraLedger::overtop_pairs`] — and the seedling takes the site.
/// Any other stand holds its site against every seed and clears the site's arm.
#[allow(clippy::too_many_arguments)]
fn germinate(
    config: &FloraConfig,
    tick: u64,
    birth_tick: u64,
    world_seed: u64,
    view: &VoxelView<'_>,
    stands: &crate::StandStore,
    ground: &mut Vec<Ground>,
    ledger: &mut FloraLedger,
    sky: &mut Vec<(Site, f64)>,
    tested: &[usize],
    daylight: f64,
    mut trace: Option<&mut AttemptTrace>,
    death_log: &mut Vec<DeathRecord>,
    field: &crate::GroundCover,
    pending: &mut PendingBirths,
    cols: Option<&crate::columns::StandColumns>,
    mut ahead: Option<&mut Ahead>,
) {
    use crate::columns::find as find_in;
    cubarium_voxel::voxel_seq!(gmsp, "germ.draw");
    let traced = trace.as_ref().map(|t| t.species);
    // (site, winner, the ground cover it comes up through, whether that cover is the
    // ground-cover field's)
    let mut winners: Vec<(Site, Species, Option<Species>, bool)> = Vec::new();
    for &gi in tested {
        let site = ground[gi].site;
        // Each place on the face ([`FaceLayer`]) runs its own lottery among its own
        // species' banks, against its own occupant: a plant seed never meets the glowcap
        // on its face and a spore never meets the plant.
        for place in FaceLayer::ALL {
        // A bare place takes any seed that passes; a place held by a **ground cover** takes
        // only a seed that may come up through that cover, on its own draw, and keeps an
        // arm across checks — that is an overtopping arm; any other stand holds its place,
        // and a place that has gained such a stand clears its arm.
        // A face holding two plants (CONTEST, `FaceLayer::Under`) takes no third.
        let ro = cols;
        if place == FaceLayer::Plant && find_in(ro, config, stands, site, FaceLayer::Under).is_some() {
            *ground[gi].arm_mut(place) = None;
            continue;
        }
        let held_here = find_in(ro, config, stands, site, place);
        let cover = match held_here.ok_or(()) {
            // **The ground-cover field in the cover's role** (GROUNDCOVER-2, plan 3.3.8): a
            // plant seed on a field cell lies under a species' cover with probability that
            // cover (one keyed draw per check), and is then held to today's rule for coming
            // up through a cover stand; on the free share the face is bare.
            Err(_) if place == FaceLayer::Plant => field.cell_at(site).and_then(|cell| {
                let key = view.config.index(site.x as i64, site.y, site.z) as u64;
                let mut u = Rng::keyed(DOMAIN_FIELD_LANDING, world_seed, key, tick).unit();
                cell.stocks.iter().find_map(|s| {
                    if u < s.cover {
                        return Some(s.species);
                    }
                    u -= s.cover;
                    None
                })
            }),
            Err(_) => None,
            Ok(si) if config.species(stands[si].species).ground_cover => Some(stands[si].species),
            Ok(_) => {
                *ground[gi].arm_mut(place) = None;
                continue;
            }
        };
        let field_cover = cover.is_some() && held_here.is_none();
        let under_cover = cover.is_some();
        let mut counts = [0u64; Species::COUNT];
        for c in &ground[gi].seeds {
            counts[c.species.index()] += seeds_in(c, package_of(config.species(c.species)));
        }
        let mut candidates: Vec<(Species, u64)> = Vec::new();
        // The traced species' record for this check (a study's, [`AttemptTrace`]).
        let mut rec = Attempts::default();
        for species in Species::ALL {
            if config.face_layer(species) != place {
                continue;
            }
            let n = counts[species.index()];
            let sc = config.species(species);
            // With the ground-cover field on, a cover species is never a stand.
            if crate::groundcover::in_field(config, species) {
                continue;
            }
            // MYC-SWITCH: the glowcap is a mycelium on the ground now (`mycelium.rs`), never
            // a stand: no saprotroph seed comes up.
            if sc.trophic == crate::Trophic::Saprotroph {
                continue;
            }
            let mine = traced == Some(species) && n > 0;
            if mine {
                rec.bank_checks += 1;
            }
            if n == 0 || cover.is_some_and(|c| !may_overtop(config, species, c)) {
                rec.cover_forbidden += u32::from(mine);
                continue;
            }
            let ahead_verdict = ahead.as_deref_mut().and_then(|a| a.verdict(config, site, species));
            let verdict = match ahead_verdict {
                Some((verdict, vis)) => {
                    // The cache entry the call would have made.
                    crate::step::sky_note(sky, site, vis);
                    #[cfg(debug_assertions)]
                    {
                        let mut one = vec![(site, vis)];
                        debug_assert_eq!(
                            verdict,
                            crate::step::establishes_with(view, &mut one, ground, stands, config, site, species, daylight, ro),
                            "a verdict read ahead is the one read now"
                        );
                    }
                    verdict
                }
                None => cubarium_voxel::voxel_spot!("germ.establish", { crate::step::establishes_with(view, sky, ground, stands, config, site, species, daylight, ro) }),
            };
            if verdict == Establish::Canopy {
                // Every other gate passed; the light through the taller foliage cannot pay
                // the newborn's upkeep. The seeds stay banked for a gap.
                ledger.canopy_refused[species.index()] += 1;
                rec.gate_fail += u32::from(mine);
                rec.gate_canopy += u32::from(mine);
                continue;
            }
            if verdict != Establish::Yes {
                rec.gate_fail += u32::from(mine);
                if mine {
                    let (dead_wood, litter) = substrate_pools_in_box(view, ground, site, sc);
                    let vis = crate::step::sky_at(sky, view, site);
                    let g = establishment_gates_with_sky(view, site, sc, vis, dead_wood, litter);
                    let night = sc.trophic == crate::Trophic::Photo && daylight <= 0.0;
                    rec.gate_light += u32::from(night || !g.light_ok);
                    rec.gate_moisture += u32::from(!g.pore_ok);
                    rec.gate_saturation += u32::from(!g.aeration_ok);
                    rec.gate_flooding += u32::from(!g.depth_ok);
                    rec.gate_other += u32::from(!night && g.passes());
                }
                continue;
            }
            rec.gate_pass += u32::from(mine);
            candidates.push((species, lottery_weight(n, sc)));
        }
        // The plant's draw keeps the site's own key; the fungus's is its own stream.
        let site_index = view.config.index(site.x as i64, site.y, site.z) as u64
            ^ ((place.index() as u64) << 48);
        // Under a cover the lottery's winner must also win its per-check draw to arm (or,
        // without arming, to sprout): coming up through a mat is harder than a gap.
        let drawn = || {
            lottery(world_seed, site_index, tick, &candidates).filter(|&sp| {
                !under_cover
                    || overtops(
                        world_seed,
                        site_index,
                        tick,
                        config.species(sp).overtop_per_check,
                    )
            })
        };
        let armed_before = ground[gi].arm(place);
        let now = if config.sprout_after_arming {
            arm_or_sprout(ground[gi].arm_mut(place), &candidates, drawn)
        } else {
            drawn()
        };
        if let (Some(t), Some(trace)) = (traced, trace.as_deref_mut())
            && (rec.bank_checks > 0 || armed_before == Some(t))
        {
            if armed_before == Some(t) && now != Some(t) {
                rec.arm_lost += 1;
            }
            // A draw was held unless an arm sprouted (the same keyed draw, read again).
            let drew = !config.sprout_after_arming || now.is_none();
            if drew && candidates.iter().any(|&(s, _)| s == t) {
                if lottery(world_seed, site_index, tick, &candidates) != Some(t) {
                    rec.lottery_lost += 1;
                } else if under_cover && !overtops(world_seed, site_index, tick, config.species(t).overtop_per_check) {
                    rec.draw_failed += 1;
                } else if config.sprout_after_arming {
                    rec.arms += 1;
                }
            }
            let r = trace.sites.entry(site).or_default();
            r.bank_checks += rec.bank_checks;
            r.cover_forbidden += rec.cover_forbidden;
            r.gate_fail += rec.gate_fail;
            r.gate_pass += rec.gate_pass;
            r.gate_light += rec.gate_light;
            r.gate_moisture += rec.gate_moisture;
            r.gate_saturation += rec.gate_saturation;
            r.gate_flooding += rec.gate_flooding;
            r.gate_other += rec.gate_other;
            r.lottery_lost += rec.lottery_lost;
            r.draw_failed += rec.draw_failed;
            r.arms += rec.arms;
            r.arm_lost += rec.arm_lost;
        }
        if let Some(species) = now {
            winners.push((site, species, cover, field_cover));
        }
        }
    }
    // One winner per place. A later slot that touches this face will see it settled.
    cubarium_voxel::voxel_seq_next!(gmsp, "germ.births");
    #[cfg(feature = "profile")]
    let before = pending.born.len();
    pending.born.reserve(winners.len());
    for (site, species, cover, field_cover) in winners {
        let sc = config.species(species);
        let Ok(gi) = ground.binary_search_by_key(&site, |g| g.site) else {
            continue;
        };
        // The place as the draw saw it, or nothing happens: a seed is never spent on a
        // birth that does not happen. Under a cover, the occupant must still be that
        // cover, and one this seedling may take.
        let place = config.face_layer(species);
        let held = find_stand(config, stands, site, place);
        let beneath_free = place != FaceLayer::Plant || find_stand(config, stands, site, FaceLayer::Under).is_err();
        let same = beneath_free
            && match (held, cover) {
                (Err(_), None) => true,
                (Ok(si), Some(c)) => !field_cover && stands[si].species == c && may_overtop(config, species, c),
                (Err(_), Some(c)) => field_cover && may_overtop(config, species, c),
                _ => false,
            };
        if !same {
            continue;
        }
        // **CONTEST** (Wrysk 2026-10-05): a seedling that is not itself a ground cover — a
        // woody seed — comes up *beside* the cover, a recruit in the place beneath, and
        // the cover lives on; only a cover coming up through a cover replaces it. On a
        // field cell the recruit holds the face's plant place and shares the face with the
        // field, which shades it until its crown rises above the sward and is shaded by it
        // after (`step::light_per_stand`): it is never killed or killing at sprouting.
        let recruit = held.is_ok() && !sc.ground_cover;
        let Some((organic, mineral)) = spend_seed(&mut ground[gi], species, package_of(sc)) else {
            continue;
        };
        if let Ok(si) = held
            && !recruit
        {
            let cover = stands[si];
            pending.gone.push(si);
            if let Some(a) = ahead.as_deref_mut() {
                a.stands_moved(cover.site);
                a.ground_moved(cover.site);
                // Its wood may fall along a line of other sites' ground.
                a.spent |= config.species(cover.species).falls;
            }
            die(config, view, &cover, ground, ledger, DeathCause::Overtopped, death_log);
            ledger.overtopped[cover.species.index()] += 1;
            ledger.overtop_pairs[cover.species.index()][species.index()] += 1;
            ledger.overtopped_organic[cover.species.index()] += cover.material();
        }
        if traced == Some(species)
            && let Some(trace) = trace.as_deref_mut()
        {
            let r = trace.sites.entry(site).or_default();
            if cover.is_some() {
                r.births_through_cover += 1;
            } else {
                r.births_bare += 1;
            }
        }
        let mut b = newborn(config, ledger, site, species, organic, mineral);
        b.last_step_tick = birth_tick;
        if recruit {
            b.place = FaceLayer::Under;
            ledger.recruits[species.index()] += 1;
        } else if field_cover {
            ledger.recruits[species.index()] += 1;
        }
        if let Some(a) = ahead.as_deref_mut() {
            a.stands_moved(b.site);
            // The seed spent is the site's bank, which no verdict reads; noted all the same.
            a.ground_moved(b.site);
        }
        pending.push(config, stands, view.config.voxel_m, b);
        ledger.establishments += 1;
        ledger.seeds_germinated[species.index()] += 1;
    }
    #[cfg(feature = "profile")]
    if before != 0 && pending.born.len() > before {
        cubarium_voxel::profile::spot::count("germ.merge.saved", 1);
    }
}

/// The one-check arming delay, for one tested site with no stand on it — or one a ground
/// cover holds, where `passing` is the banks that [`may_overtop`] that cover alone. A site armed at
/// the last check sprouts its armed species now if that species still passes
/// (`passing`); otherwise this check's lottery (`draw`) arms the site for the next one, or
/// clears it when nothing passes. Returns the species to germinate now.
///
/// The lottery is drawn once, at the arming check, and not again at the sprouting one: a
/// second draw would make a winner win twice running, which squares the lottery's weights.
pub(crate) fn arm_or_sprout(
    arm: &mut Option<Species>,
    passing: &[(Species, u64)],
    draw: impl FnOnce() -> Option<Species>,
) -> Option<Species> {
    if let Some(armed) = arm.take()
        && passing.iter().any(|&(s, _)| s == armed)
    {
        return Some(armed);
    }
    *arm = draw();
    None
}

/// A stand built out of one funded package: the seed that germinated or the runner that
/// rooted. Its id is the next birth.
fn newborn(
    config: &FloraConfig,
    ledger: &mut FloraLedger,
    site: Site,
    species: Species,
    organic: f64,
    mineral: f64,
) -> Stand {
    let id = ledger.births;
    ledger.births += 1;
    built(config, id, site, species, organic, mineral)
}

/// The stand one **minimum package** of `species` would build on `site` — the newborn the
/// canopy gate asks about ([`crate::step::canopy_pays`]) — with no id and no mineral.
pub(crate) fn newborn_stand(config: &FloraConfig, site: Site, species: Species) -> Stand {
    built(config, u64::MAX, site, species, package_of(config.species(species)), 0.0)
}

/// A stand built out of `organic` units of material on `site`, its foliage binned.
fn built(config: &FloraConfig, id: u64, site: Site, species: Species, organic: f64, mineral: f64) -> Stand {
    let sc = config.species(species);
    let (wood, foliage, reserve) = newborn_stocks(sc, organic);
    let mut born = Stand {
        last_step_tick: 0,
        last_send_tick: None,
        id,
        site,
        species,
        stage: Stage::Alive,
        wood,
        foliage,
        reserve,
        light: 0.0,
        moisture: 0.0,
        water_m3: 0.0,
        mineral,
        aeration_stress: 0.0,
        parcel: 0.0,
        layer_stock: [0.0; crate::MAX_FOLIAGE_LAYERS],
        profile_stage: 0,
        defence: 0.0,
        nectar: 0.0,
        fruit: 0.0,
        fruit_age_s: 0.0,
        fruit_rest_s: 0.0,
        crop: crate::Crop::default(),
        cured: false,
        dry_s: 0.0,
        support: None,
        place: config.face_layer(species),
    };
    // A newborn's foliage goes into its seedling profile bottom-up, like any other tissue.
    born.bin_foliage(sc, config.voxel_m);
    born
}

/// Sample Binomial(n, p) from the site's keyed stream, without visiting each seed.
/// Symmetry keeps p <= 1/2. Below ten expected successes, invert geometric waiting
/// times between successes: their count before trial n is exactly binomial, with
/// fewer than eleven draws on average and no truncated tail. Otherwise use BTPE.
fn sample_binomial(rng: &mut Rng, n: u64, p: f64) -> u64 {
    if n == 0 || p <= 0.0 || p.is_nan() {
        return 0;
    }
    if p >= 1.0 {
        return n;
    }
    if n == 1 {
        return u64::from(rng.unit() < p);
    }
    if p > 0.5 {
        return n - sample_binomial(rng, n, 1.0 - p);
    }
    if n as f64 * p < 10.0 {
        let log_failure = (-p).ln_1p();
        let mut remaining = n;
        let mut successes = 0;
        while remaining > 0 {
            // unit() is in [0, 1), so ln(1 - unit()) is finite, including at 0.
            let failures = ((-rng.unit()).ln_1p() / log_failure).floor();
            if failures >= remaining as f64 {
                break;
            }
            remaining -= failures as u64 + 1;
            successes += 1;
        }
        return successes;
    }
    binomial_btpe(rng, n, p)
}

/// BTPE: Kachitvichyanukul & Schmeiser (1988), CACM 31(2), 216–222,
/// doi:10.1145/42372.42381. Triangle, parallelogram and exponential proposals
/// have bounded expected rejection cost. Acceptance uses the binomial PMF ratio
/// to its mode, not a normal or Poisson approximation.
fn binomial_btpe(rng: &mut Rng, n: u64, p: f64) -> u64 {
    let q = 1.0 - p;
    let mean = n as f64 * p;
    let variance = mean * q;
    let mode_f = mean + p;
    let mode = mode_f as u64;
    let center = mode as f64 + 0.5;
    let radius = (2.195 * variance.sqrt() - 4.6 * q).floor() + 0.5;
    let left = center - radius;
    let right = center + radius;
    let height = 0.134 + 20.5 / (15.3 + mode as f64);
    let left_slope = (mode_f - left) / (mode_f - left * p);
    let right_slope = (right - mode_f) / (right * q);
    let lambda_left = left_slope * (1.0 + 0.5 * left_slope);
    let lambda_right = right_slope * (1.0 + 0.5 * right_slope);
    let area2 = radius * (1.0 + 2.0 * height);
    let area3 = area2 + height / lambda_left;
    let area4 = area3 + height / lambda_right;
    loop {
        let u = rng.unit() * area4;
        let mut v = rng.unit();
        if u <= radius {
            return (center - radius * v + u).floor() as u64;
        }
        let candidate = if u <= area2 {
            let x = left + (u - radius) / height;
            v = v * height + 1.0 - (x - center).abs() / radius;
            if v <= 0.0 || v > 1.0 {
                continue;
            }
            x.floor()
        } else {
            // Zero is possible from unit(); reject it before taking a tail log.
            if v == 0.0 {
                continue;
            }
            if u <= area3 {
                let x = (left + v.ln() / lambda_left).floor();
                v *= (u - area2) * lambda_left;
                x
            } else {
                let x = (right - v.ln() / lambda_right).floor();
                v *= (u - area3) * lambda_right;
                x
            }
        };
        if candidate < 0.0 || candidate > n as f64 {
            continue;
        }
        let y = candidate as u64;
        let distance = y.abs_diff(mode);
        if distance <= 20 || distance as f64 >= 0.5 * variance - 1.0 {
            let odds = p / q;
            let scale = (n as f64 + 1.0) * odds;
            let mut ratio = 1.0;
            for i in mode.min(y) + 1..=mode.max(y) {
                let step = scale / i as f64 - odds;
                if y > mode {
                    ratio *= step;
                } else {
                    ratio /= step;
                }
            }
            if v <= ratio {
                return y;
            }
            continue;
        }
        let k = distance as f64;
        let bound = k / variance * ((k * (k / 3.0 + 0.625) + 1.0 / 6.0) / variance + 0.5);
        let normal = -0.5 * k * k / variance;
        let log_v = v.ln();
        if log_v < normal - bound {
            return y;
        }
        if log_v > normal + bound {
            continue;
        }
        let x1 = y as f64 + 1.0;
        let f1 = mode as f64 + 1.0;
        let z = (n - mode) as f64 + 1.0;
        let w = (n - y) as f64 + 1.0;
        let delta = if y >= mode { k } else { -k };
        // Corrected signs for the Stirling terms (the 1988 paper adds all four).
        let log_ratio = center * (f1 / x1).ln()
            + ((n - mode) as f64 + 0.5) * (z / w).ln()
            + delta * (w * p / (x1 * q)).ln()
            + binomial_stirling(f1)
            + binomial_stirling(z)
            - binomial_stirling(x1)
            - binomial_stirling(w);
        if log_v <= log_ratio {
            return y;
        }
    }
}

/// Stirling's log-factorial correction in BTPE's final PMF comparison.
fn binomial_stirling(x: f64) -> f64 {
    let x2 = x * x;
    (13860.0 - (462.0 - (132.0 - (99.0 - 140.0 / x2) / x2) / x2) / x2) / (166320.0 * x)
}

/// One check's decay for one site's bank. A bin whose **start** is past `seed_max_age_s`
/// falls to litter whole, and so does dust too small to be a seed. Every other bin loses
/// **whole seeds**: each survives the time since the site's last check —
/// `min(period, age)`, so a bin opened since then pays only for its own age —
/// with probability `exp(−seed_attrition_per_s · t)`. One keyed binomial sample per
/// cohort counts its dead seeds, with bounded expected work independent of its size. A dead
/// seed's `1 / n` of the bin's organic matter and mineral goes to litter with its energy:
/// paid decay, never deletion.
///
/// A seed that landed partway through the period pays for the whole of it: at most one
/// period's attrition (under 0.5 % at every species' rate) and the price of not touching
/// the site between checks.
fn age_bank(
    config: &FloraConfig,
    view: &VoxelView<'_>,
    world_seed: u64,
    tick: u64,
    period: u64,
    g: &mut Ground,
    ledger: &mut FloraLedger,
) {
    if g.seeds.is_empty() {
        return;
    }
    let cap = config.litter_energy_cap;
    let site_index = view.config.index(g.site.x as i64, g.site.y, g.site.z) as u64;
    let mut rng = Rng::keyed(DOMAIN_ATTRITION, world_seed, site_index, tick);
    let taken = std::mem::take(&mut g.seeds);
    let mut kept: Vec<SeedCohort> = Vec::with_capacity(taken.len());
    for mut c in taken {
        let sc = config.species(c.species);
        let slot = c.species.index();
        let e_v = sc.energy_density;
        let n = seeds_in(&c, package_of(sc));
        if n == 0 || c.age_s(tick) > sc.seed_max_age_s {
            add_litter_cap(cap, g, c.organic, c.mineral, e_v * c.organic, ledger);
            ledger.seeds_died[slot] += n;
            continue;
        }
        let elapsed_s = c.age_ticks(tick).min(period) as f64 * DT;
        let p = 1.0 - (-sc.seed_attrition_per_s * elapsed_s).exp();
        let dead = sample_binomial(&mut rng, n, p);
        if dead == n {
            add_litter_cap(cap, g, c.organic, c.mineral, e_v * c.organic, ledger);
            ledger.seeds_died[slot] += n;
            continue;
        }
        if dead > 0 {
            let f = dead as f64 / n as f64;
            let (organic, mineral) = (c.organic * f, c.mineral * f);
            c.organic -= organic;
            c.mineral -= mineral;
            add_litter_cap(cap, g, organic, mineral, e_v * organic, ledger);
            ledger.seeds_died[slot] += dead;
        }
        kept.push(c);
    }
    g.seeds = kept;
}

// ------------------------------------------------------------------- 9. propagules

/// A runner daughter paid for this tick, built after the sweep so no index moves under it.
struct Daughter {
    site: Site,
    species: Species,
    organic: f64,
    mineral: f64,
    donor: u64,
    origin: Site,
}

/// The factor on a donor's [`SpeciesConfig::propagule_rate`] from its caps:
/// `1 − s + s · min(P / (alpha · W), 1)`, `s` its [`SpeciesConfig::propagule_cap_share`].
/// 1 for a species whose share is 0, and for a stand with no foliage capacity to read.
pub(crate) fn propagule_fullness_factor(sc: &SpeciesConfig, stand: &Stand) -> f64 {
    let s = sc.propagule_cap_share.clamp(0.0, 1.0);
    if !(s > 0.0) {
        return 1.0;
    }
    let full = sc.alpha * stand.wood;
    let fullness = if full > 0.0 && full.is_finite() {
        (stand.foliage / full).clamp(0.0, 1.0)
    } else {
        return 1.0;
    };
    1.0 - s + s * fullness
}

enum PropagationPlan {
    Runner(Vec<(Site, Establish)>),
    Seed(Landing),
    /// A spore's landing as the ground stood when the sweep began (PLANT-THREADS). A
    /// saprotroph's gate reads the dead wood and litter around each face it tries, and a
    /// seed lost earlier in the sweep is litter there: the sweep takes this landing only
    /// while no such litter has fallen within its reads ([`spore_reads_reach`]), and reads
    /// the ground again otherwise.
    Spore(Landing),
    /// Read in the serial sweep: a saprotroph's runner, whose target reads the substrate.
    Serial,
}

/// How far from a spore donor's column, in columns along x and along z, its landing reads the
/// ground ([`spore_target`], [`dark_spore_target`]): a face within `hop`, and around it the
/// substrate box ([`crate::step::substrate_pools_in_box`]) of `rooting_radius`.
fn spore_reads_reach(sc: &SpeciesConfig) -> i64 {
    i64::from(sc.hop) + i64::from(sc.rooting_radius)
}

/// Whether column `b` lies within `reach` columns of `a` on both axes, by the shorter way
/// round on each (on a ring's z, which does not wrap, that only widens it: the safe side).
fn columns_within(c: &cubarium_voxel::Config, a: Site, b: Site, reach: i64) -> bool {
    let near = |p: u32, q: u32, period: u32| {
        let d = (i64::from(p) - i64::from(q)).abs();
        d.min(i64::from(period) - d) <= reach
    };
    near(a.x, b.x, c.width) && near(a.z, b.z, c.depth)
}

/// Only packages that can leave need target work. Funding here is a read-only preview;
/// the ordered sweep below still pays and books each donor exactly once.
#[allow(clippy::too_many_arguments)]
#[cfg(test)]
fn plan_propagation(
    config: &FloraConfig,
    view: &VoxelView<'_>,
    ground: &[Ground],
    stands: &crate::StandStore,
    donors: &[u32],
    sky: &[(Site, f64)],
    tick: u64,
    dt: f64,
    daylight: f64,
    threads: usize,
) -> Vec<Vec<(usize, PropagationPlan)>> {
    plan_propagation_with(config, view, ground, stands, donors, sky, tick, BodyTime::Fixed(dt), tick, daylight, threads, None, None)
}

/// [`plan_propagation`] through the step's column index, when there is one.
#[allow(clippy::too_many_arguments)]
fn plan_propagation_with(
    config: &FloraConfig,
    view: &VoxelView<'_>,
    ground: &[Ground],
    stands: &crate::StandStore,
    donors: &[u32],
    sky: &[(Site, f64)],
    tick: u64,
    time: BodyTime,
    cycle_start: u64,
    daylight: f64,
    threads: usize,
    cols: Option<&crate::columns::StandColumns>,
    bed: Option<&LakeBed>,
) -> Vec<Vec<(usize, PropagationPlan)>> {
    // The reference the same-result tests hold the spore plans to: every spore read in the sweep.
    let spores_in_sweep = crate::step::serial_reference();
    // PAR-FINISH: pieces of at least 64 donors, up to 8 a worker. A donor's plan costs from
    // nothing (no package) to a runner's search of its reach box, and the runners bunch,
    // so one chunk a worker left most of them waiting on one (3.35 ms on one thread,
    // 1.59 on twelve). Every donor's plan is its own; they come back in donor order.
    cubarium_voxel::voxel_seq!(psp, "propagate.plan.donors");
    let mut plans = crate::step::for_pieces(
        donors.len(),
        threads,
        64,
        8,
        |range| {
            let mut scratch: Vec<(Site, f64)> = Vec::new();
            let scratch = &mut scratch;
            let mut plans = Vec::new();
            for si in range.map(|m| donors[m] as usize) {
                let donor = &stands[si];
                let dt = time.dt(donor.last_step_tick);
                if dt == 0.0 || donor.cured || donor.sent_since(cycle_start) {
                    continue;
                }
                let sc = config.species(donor.species);
                // MYC-SWITCH: a saprotroph stand (none is founded or germinates any more)
                // casts no spores and sends no runner: the mycelium's spores are rule 7's.
                if sc.trophic == crate::Trophic::Saprotroph {
                    continue;
                }
                let mut parcel = donor.parcel;
                if donor.wood >= sc.donor_min {
                    let ask =
                        (sc.propagule_rate * dt * propagule_fullness_factor(sc, donor)).max(0.0);
                    let floor = sc.donor_reserve_floor * sc.reserve_cap * donor.wood;
                    let take = (donor.reserve - floor)
                        .max(0.0)
                        .min(ask)
                        .min(donor.reserve.max(0.0));
                    if take > 0.0 {
                        parcel += take / (1.0 + sc.build);
                    }
                }
                let package = package_of(sc);
                if package <= 0.0 || parcel < package {
                    continue;
                }
                let home_index = view
                    .config
                    .index(donor.site.x as i64, donor.site.y, donor.site.z)
                    as u64;
                let runner = sc.clonal_share > 0.0
                    && Rng::keyed(DOMAIN_CLONAL, view.config.seed, home_index, tick).unit()
                        < sc.clonal_share;
                let plan = if runner && sc.trophic == crate::Trophic::Photo {
                    PropagationPlan::Runner(plan_runner(
                        view, config, sky, scratch, ground, stands, donor, daylight, cols, bed,
                    ))
                } else if runner || (spores_in_sweep && sc.dispersal == Dispersal::Spores) {
                    PropagationPlan::Serial
                } else if sc.dispersal == Dispersal::Spores {
                    // Read below, one task a few donors: a spore's landing costs a hundred
                    // times a seed's, and the spore donors bunch in the dark.
                    PropagationPlan::Spore(Landing::Retry)
                } else {
                    PropagationPlan::Seed(landing(
                        view,
                        ground,
                        config,
                        sc,
                        donor.site,
                        donor.wood,
                        view.config.seed,
                        tick,
                    ))
                };
                plans.push((si, plan));
            }
            plans
        },
    );
    cubarium_voxel::voxel_seq_next!(psp, "propagate.plan.spores");
    let spores: Vec<(usize, usize)> = plans
        .iter()
        .enumerate()
        .flat_map(|(k, chunk)| {
            chunk.iter().enumerate().filter(|(_, (_, plan))| matches!(plan, PropagationPlan::Spore(_))).map(move |(j, _)| (k, j))
        })
        .collect();
    if !spores.is_empty() {
        // PAR-FINISH: a spore's landing is its tries' faces' gates, each a sky ray and a
        // substrate box, and one landing alone could hold the workers up (a dark spore's tries
        // see every roofed face in their columns). So its draws are made first, a spore a
        // task ([`spore_tries`]); every face's gates are then read on the workers, all the
        // spores' faces in one list; and each landing is picked from its own faces' gates in
        // their order ([`spore_pick`]), as [`spore_target`] reads them one by one.
        let groups = spores.len().min(4 * threads.max(1));
        let per = spores.len().div_ceil(groups);
        cubarium_voxel::voxel_seq!(ssp, "spores.tries");
        let tries: Vec<SporeTries> = crate::step::par_map(groups, threads, |g| {
            spores[(g * per).min(spores.len())..((g + 1) * per).min(spores.len())]
                .iter()
                .map(|&(k, j)| {
                    let donor = &stands[plans[k][j].0];
                    spore_tries(view, config.species(donor.species), donor.site, view.config.seed, tick)
                })
                .collect::<Vec<SporeTries>>()
        })
        .into_iter()
        .flatten()
        .collect();
        let faces: Vec<(usize, Site)> = tries
            .iter()
            .enumerate()
            .flat_map(|(i, t)| t.cands.iter().map(move |&(site, _)| (i, site)))
            .collect();
        let species: Vec<Species> = spores.iter().map(|&(k, j)| stands[plans[k][j].0].species).collect();
        let (faces_ro, species_ro) = (&faces[..], &species[..]);
        cubarium_voxel::voxel_seq_next!(ssp, "spores.gates");
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::spot::count("spores.faces", faces.len() as u64);
        let gates: Vec<(bool, f64)> = crate::step::for_pieces(faces.len(), threads, SPORE_FACE_PIECE, 8, |range| {
            cubarium_voxel::voxel_spot!("propagate.spores.workers", {
                faces_ro[range]
                    .iter()
                    .map(|&(i, site)| spore_gate(view, ground, site, config.species(species_ro[i])))
                    .collect::<Vec<_>>()
            })
        })
        .concat();
        cubarium_voxel::voxel_seq_next!(ssp, "spores.pick");
        #[cfg(test)]
        crate::step::finish_count(crate::step::FinishCount::SporeFaces, faces.len() as u64);
        let mut at = 0;
        for ((&(k, j), t), &sp) in spores.iter().zip(tries).zip(&species) {
            let n = t.cands.len();
            let target = spore_pick(t, &gates[at..at + n], config.species(sp).dark_spore_bias);
            at += n;
            plans[k][j].1 = PropagationPlan::Spore(target);
        }
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::spot::count("propagate.spores.planned", spores.len() as u64);
    }
    plans
}

/// PAR-FINISH: the fewest spore faces a worker reads the gates of: one, as a face's gates
/// (a substrate box, and for the few that pass it a sky ray) cost from a few to tens of
/// microseconds, measured 1.1 ms for 33 faces before [`spore_gate`] skipped the shut faces' rays.
const SPORE_FACE_PIECE: usize = 1;

/// PAR-FINISH: a spore landing's draws ([`spore_target`]'s, or [`dark_spore_target`]'s):
/// the faces its tries reach in the order the landing reads them, `true` for a column's
/// highest face, and its stream after the tries' draws.
struct SporeTries {
    cands: Vec<(Site, bool)>,
    rng: Rng,
    dark: bool,
}

/// [`spore_target`]'s draws for a donor of `sc` on `home`, its faces' gates unread: the same
/// stream, the same tries and the same faces in the same order.
fn spore_tries(view: &VoxelView<'_>, sc: &SpeciesConfig, home: Site, world_seed: u64, tick: u64) -> SporeTries {
    let home_index = view.config.index(home.x as i64, home.y, home.z) as u64;
    let dark = sc.dark_spore_bias > 0.0 && sc.dark_sky_max > 0.0;
    let c = view.config;
    let hop = sc.hop as i64;
    let span = (2 * hop + 1) as usize;
    let mut rng = Rng::keyed(DOMAIN_SPORES, world_seed, home_index, tick);
    let mut cands = Vec::new();
    for _ in 0..sc.spore_tries.max(1) {
        let dx = rng.below(span) as i64 - hop;
        let dz = rng.below(span) as i64 - hop;
        let z = home.z as i64 + dz;
        if (dx, dz) == (0, 0) {
            continue;
        }
        let Some(z) = c.wrap().z(z) else { continue };
        let (x, z) = (home.x as i64 + dx, z as u32);
        let Some(top) = landing_support(view, x, z) else {
            continue;
        };
        if top != home {
            cands.push((top, true));
        }
        if !dark {
            continue;
        }
        for y in view.supports_in_column(x, z) {
            if y >= top.y || (i64::from(y) - i64::from(home.y)).abs() > hop {
                continue;
            }
            let site = Site { x: top.x, y, z };
            if site == home {
                continue;
            }
            cands.push((site, false));
        }
    }
    SporeTries { cands, rng, dark }
}

/// Test plumbing (PAR-FINISH): [`spore_tries`]' faces and the stream after them.
#[cfg(test)]
pub(crate) fn spore_tries_for_tests(view: &VoxelView<'_>, sc: &SpeciesConfig, home: Site, world_seed: u64, tick: u64) -> (Vec<(Site, bool)>, SporeTriesForTests) {
    let t = spore_tries(view, sc, home, world_seed, tick);
    (t.cands.clone(), SporeTriesForTests(t))
}

/// Test plumbing (PAR-FINISH): a spore's tries, held for [`spore_pick_for_tests`].
#[cfg(test)]
pub(crate) struct SporeTriesForTests(SporeTries);

/// Test plumbing (PAR-FINISH): [`spore_pick`] with each face's gates read here, one by one,
/// as the plan reads them ([`spore_gate`]).
#[cfg(test)]
pub(crate) fn spore_pick_for_tests(view: &VoxelView<'_>, ground: &[Ground], sc: &SpeciesConfig, tries: (Vec<(Site, bool)>, SporeTriesForTests)) -> Landing {
    let gates: Vec<(bool, f64)> = tries.0.iter().map(|&(site, _)| spore_gate(view, ground, site, sc)).collect();
    spore_pick(tries.1.0, &gates, sc.dark_spore_bias)
}

/// The landing [`spore_target`] picks from `t`'s faces, `gates` each face's `(passes,
/// darkness)` ([`ground_gates`]) in their order. Without the dark bias: the first face that
/// passes, else litter on the last tried. With it: one face drawn by its darkness weight
/// among those that pass, else litter on the last highest face tried.
fn spore_pick(t: SporeTries, gates: &[(bool, f64)], bias: f64) -> Landing {
    let SporeTries { cands, mut rng, dark } = t;
    if !dark {
        if let Some(k) = gates.iter().position(|g| g.0) {
            return Landing::Bank(cands[k].0);
        }
        return cands.last().map_or(Landing::Retry, |c| Landing::Lost(c.0));
    }
    let last = cands.iter().rev().find(|c| c.1).map(|c| c.0);
    let mut weighed: Vec<(Site, f64)> = Vec::new();
    for (&(site, top), &(passes, darkness)) in cands.iter().zip(gates) {
        if top {
            if passes {
                weighed.push((site, 1.0 + bias * darkness));
            }
        } else if darkness > 0.0 && passes {
            weighed.push((site, bias * darkness));
        }
    }
    let total: f64 = weighed.iter().map(|w| w.1).sum();
    if !(total > 0.0) {
        return last.map_or(Landing::Retry, Landing::Lost);
    }
    let mut pick = rng.unit() * total;
    for &(site, w) in &weighed {
        if pick < w {
            return Landing::Bank(site);
        }
        pick -= w;
    }
    Landing::Bank(weighed[weighed.len() - 1].0)
}

/// Photosynthetic gates read water, light and mineral, unchanged during the donor
/// sweep. Wood/foliage and occupancy also stay fixed until daughters are applied.
/// Keep rejected candidates in traversal order: a claimed face must not increment
/// canopy refusals, and wrapped duplicates count just as in the original search.
#[allow(clippy::too_many_arguments)]
fn plan_runner(
    view: &VoxelView<'_>,
    config: &FloraConfig,
    sky: &[(Site, f64)],
    scratch: &mut Vec<(Site, f64)>,
    ground: &[Ground],
    stands: &crate::StandStore,
    donor: &Stand,
    daylight: f64,
    cols: Option<&crate::columns::StandColumns>,
    bed: Option<&LakeBed>,
) -> Vec<(Site, Establish)> {
    use crate::columns::find as find_in;
    let mut candidates = Vec::new();
    if daylight <= 0.0 {
        return candidates;
    }
    let sc = config.species(donor.species);
    let place = config.face_layer(donor.species);
    let reach = i64::from(sc.runner_reach);
    let home = donor.site;
    for z in view.config.wrap().z_span(home.z, reach as u32).iter() {
        for dx in -reach..=reach {
            if dx == 0 && z == home.z {
                continue;
            }
            let Some(site) = support_near(view, i64::from(home.x) + dx, z as u32, home.y) else {
                continue;
            };
            let held = find_in(cols, config, stands, site, place).map(|i| stands[i].species);
            let full = place == FaceLayer::Plant
                && find_in(cols, config, stands, site, FaceLayer::Under).is_some();
            if site == home
                || full
                || held.is_some_and(|cover| !runner_may_take(config, donor.species, cover))
            {
                continue;
            }
            // A worker reads the existing sky cache, with one private slot for a miss.
            // No shared cache insertion or copy of the full cache is needed.
            let visibility = sky
                .binary_search_by_key(&site, |&(s, _)| s)
                .ok()
                .map_or_else(
                    || view.sky_visibility(i64::from(site.x), site.y, site.z),
                    |i| sky[i].1,
                );
            scratch.clear();
            scratch.push((site, visibility));
            let verdict = crate::step::establishes_with(
                view,
                scratch,
                ground,
                stands,
                config,
                site,
                donor.species,
                daylight,
                cols,
            );
            // A rootstock species' runner also roots on the lake bed where its shoots
            // cannot stand yet; the daughter is laid dormant.
            let verdict = if verdict == Establish::Gates && lays_rootstock(view, bed, site, sc) {
                Establish::Yes
            } else {
                verdict
            };
            candidates.push((site, verdict));
        }
    }
    candidates
}

fn pick_runner(
    candidates: &[(Site, Establish)],
    claimed: &FxHashSet<(Site, FaceLayer)>,
    place: FaceLayer,
    rng: &mut Rng,
    refused: &mut u64,
) -> Option<Site> {
    let mut free = Vec::new();
    for (site, verdict) in candidates {
        if free.contains(site) || claimed.contains(&(*site, place)) {
            continue;
        }
        match verdict {
            Establish::Yes => free.push(*site),
            Establish::Canopy => *refused += 1,
            Establish::Gates => {}
        }
    }
    if free.is_empty() {
        None
    } else {
        Some(free[rng.below(free.len())])
    }
}

/// §4.8: the donor's saving rule, and the two ways a package leaves.
///
/// Every plant step, a stand over `donor_min` asks for `propagule_rate · dt` (times its caps'
/// [`propagule_fullness_factor`] where spores come from the caps), gross, funded out
/// of its reserve above `donor_reserve_floor`; what it pays is respired for construction
/// (`c_g`) and the rest saved in [`Stand::parcel`]. When the parcel holds one
/// whole package it leaves:
///
/// - with probability [`SpeciesConfig::clonal_share`], as a **runner**: a daughter stand on
///   a free neighbouring face that passes the species' gates, built from the package
///   exactly as a germination builds one. Nothing is banked. A runner with nowhere to go
///   stays in the parcel unless `clonal_share` is 1, when it leaves as a seed instead;
/// - otherwise as **one seed**, landed by the species' [`Dispersal`] mode ([`landing`]):
///   into the bank of the site it lands on, or — a spore or water seed that finds no
///   ground — into the litter where it fell.
///
/// A mode that finds no site at all this step (a void column under a wind seed) leaves
/// the package in the parcel for the next plant step.
///
/// A spread step (PLANT-SPREAD) sends only its slice's donors' packages; they land wherever
/// they fall.
#[cfg(test)]
pub(crate) fn propagate(flora: &mut Flora, world: &World, dt: f64, threads: usize, act: &Active) {
    let tick = flora.tick;
    propagate_with(flora, world, BodyTime::Fixed(dt), tick, threads, act, None);
}

/// [`propagate`] through the step's column index, when there is one.
pub(crate) fn propagate_with(
    flora: &mut Flora,
    world: &World,
    time: BodyTime,
    cycle_start: u64,
    threads: usize,
    act: &Active,
    cols: Option<&crate::columns::StandColumns>,
) {
    ensure_wheel(flora);
    ensure_bed(flora, world);
    let Flora {
        config,
        tick,
        stands,
        ground,
        ledger,
        deliveries,
        sky,
        bank_wheel,
        death_log,
        spread_edits,
        lake_bed,
        ..
    } = flora;
    let bed = lake_bed.as_ref();
    let tick = *tick;
    let view = world.view();
    let world_seed = view.config.seed;
    let period = check_period(config);
    let daylight = world.life_daylight();
    let mut daughters: Vec<Daughter> = Vec::new();
    let mut claimed = FxHashSet::default();
    let donors = crate::spread::mine(act, spread_edits, stands);
    cubarium_voxel::voxel_seq!(spots, "propagate.plan");
    let plans = plan_propagation_with(
        config, &view, ground, stands, &donors, sky, tick, time, cycle_start, daylight, threads, cols, bed,
    );
    let mut plans = plans.iter().flatten().peekable();
    cubarium_voxel::voxel_seq_next!(spots, "propagate.sweep");
    // Where this sweep's lost seeds have fallen as litter: what a planned spore landing
    // could not have read.
    let mut littered: Vec<Site> = Vec::new();
    #[cfg(feature = "profile")]
    let mut reread = 0u64;

    for si in donors.iter().map(|&si| si as usize) {
        let plan = plans.next_if(|(i, _)| *i == si).map(|(_, plan)| plan);
        let donor = stands[si];
        let dt = time.dt(donor.last_step_tick);
        stands[si].last_step_tick = tick;
        if dt == 0.0 {
            continue;
        }
        let sc = config.species(donor.species);
        let e_v = sc.energy_density;
        let slot = donor.species.index();
        let build = 1.0 + sc.build;
        // A cured stand is dormant: it funds nothing and sends nothing until it wakes.
        // MYC-SWITCH: a saprotroph stand funds and sends nothing either (no plan was made
        // for it): the glowcap's spores are its troops' (rule 7).
        if donor.cured || sc.trophic == crate::Trophic::Saprotroph {
            continue;
        }

        // ---- what the rate asks for, and what the reserve can fund.
        if donor.wood >= sc.donor_min {
            let ask = (sc.propagule_rate * dt * propagule_fullness_factor(sc, &donor)).max(0.0);
            ledger.propagule_requested[slot] += ask / build;
            let floor = sc.donor_reserve_floor * sc.reserve_cap * donor.wood;
            let take = (donor.reserve - floor)
                .max(0.0)
                .min(ask)
                .min(donor.reserve.max(0.0));
            if take > 0.0 {
                let net = take / build;
                stands[si].reserve -= take;
                stands[si].parcel += net;
                ledger.propagule_funded[slot] += net;
                // Construction respiration, paid when the material is set aside; the
                // parcel's mineral stays in the stand until the package leaves.
                ledger.respired_out += take - net;
                ledger.heat_out += e_v * (take - net);
            }
        }

        // ---- one whole package or nothing. A stand below `donor_min` still delivers
        // material it has already paid for.
        let package = package_of(sc);
        if package <= 0.0 || stands[si].parcel < package || donor.sent_since(cycle_start) {
            continue;
        }
        let home = donor.site;
        let home_index = view.config.index(home.x as i64, home.y, home.z) as u64;

        // ---- a runner, when the draw says so and a neighbour will take it. A runner
        // that finds no face keeps its matter: the package stays in the parcel for the
        // next tick's draw (turf-establish). Only a species whose every package is a
        // runner sends it as a seed instead, so its parcel never strands.
        if sc.clonal_share > 0.0
            && Rng::keyed(DOMAIN_CLONAL, world_seed, home_index, tick).unit() < sc.clonal_share
        {
            let mut refused = 0u64;
            let target = if let Some(PropagationPlan::Runner(candidates)) = plan {
                pick_runner(
                    candidates,
                    &claimed,
                    config.face_layer(donor.species),
                    &mut Rng::keyed(DOMAIN_RUNNER, world_seed, home_index, tick),
                    &mut refused,
                )
            } else {
                runner_target_with(
                    &view,
                    config,
                    sky,
                    ground,
                    stands,
                    &daughters,
                    home,
                    donor.species,
                    world_seed,
                    tick,
                    daylight,
                    &mut refused,
                    cols,
                    bed,
                )
            };
            ledger.runner_canopy_refused[slot] += refused;
            if let Some(site) = target {
                let before = stands[si].material();
                stands[si].last_send_tick = std::num::NonZeroU64::new(tick);
                stands[si].parcel -= package;
                let mineral = pull_mineral(&mut stands[si], before, package);
                ledger.propagule_landed[slot] += package;
                claimed.insert((site, config.face_layer(donor.species)));
                daughters.push(Daughter {
                    site,
                    species: donor.species,
                    organic: package,
                    mineral,
                    donor: donor.id,
                    origin: home,
                });
                continue;
            }
            if sc.clonal_share < 1.0 {
                ledger.runner_kept[slot] += 1;
                continue;
            }
        }

        // ---- one seed.
        let target = match plan {
            Some(PropagationPlan::Seed(target)) => *target,
            Some(PropagationPlan::Spore(target))
                if !littered.iter().any(|&fell| columns_within(view.config, home, fell, spore_reads_reach(sc))) =>
            {
                *target
            }
            // A planned spore whose reach this sweep's litter fell in: read again as the plan
            // read it, against the ground as it now stands.
            Some(PropagationPlan::Spore(_)) => {
                #[cfg(feature = "profile")]
                {
                    reread += 1;
                }
                spore_reread(&view, ground, sc, home, world_seed, tick)
            }
            _ => landing(&view, ground, config, sc, home, donor.wood, world_seed, tick),
        };
        let (site, banked) = match target {
            Landing::Bank(site) => (site, true),
            Landing::Lost(site) => (site, false),
            Landing::Retry => continue,
        };
        let before = stands[si].material();
        stands[si].last_send_tick = std::num::NonZeroU64::new(tick);
        stands[si].parcel -= package;
        // The package takes the same fraction of the donor's mineral as it is of the
        // donor's whole material, parcel included.
        let mineral = pull_mineral(&mut stands[si], before, package);
        ledger.propagule_landed[slot] += package;
        let gi = provisioned_slot(config, ground, site, ledger);
        if banked {
            if ground[gi].seeds.is_empty() {
                bank_wheel[check_phase(site, period) as usize].push(site);
            }
            add_cohort(&mut ground[gi], donor.species, package, mineral, tick, sc);
            ledger.seeds_landed[slot] += 1;
            // The receipt, written where the destination is known.
            deliveries.push(DeliveryReceipt {
                tick,
                donor: donor.id,
                species: donor.species,
                recipient: site,
                organic: package,
                mineral,
                origin: home,
                via: Via::Seed,
            });
        } else {
            add_litter_cap(
                config.litter_energy_cap,
                &mut ground[gi],
                package,
                mineral,
                e_v * package,
                ledger,
            );
            ledger.seeds_lost[slot] += 1;
            littered.push(site);
        }
    }
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::spot::count("propagate.spores.reread", reread);
    cubarium_voxel::voxel_seq_next!(spots, "propagate.daughters");

    // ---- the daughters, now that the sweep is over. They join `stands` in one merge:
    // `runner_target` skips occupied and claimed faces, so no two share a site.
    let mut born: Vec<Stand> = Vec::with_capacity(daughters.len());
    for d in daughters {
        let slot = d.species.index();
        let gi = provisioned_slot(config, ground, d.site, ledger);
        // A runner onto a ground cover its species may root through
        // ([`SpeciesConfig::runners_overtop`]): the cover dies the ordinary death, booked
        // as overtopped by a runner, and the daughter takes the face.
        let place = config.face_layer(d.species);
        if let Ok(si) = find_stand(config, stands, d.site, place)
            && runner_may_take(config, d.species, stands[si].species)
            && (place != FaceLayer::Plant
                || find_stand(config, stands, d.site, FaceLayer::Under).is_err())
        {
            let cover = stands.remove(si);
            crate::spread::removed(spread_edits, stands, &[si]);
            die(
                config,
                &view,
                &cover,
                ground,
                ledger,
                DeathCause::Displaced,
                death_log,
            );
            let c = cover.species.index();
            ledger.overtopped[c] += 1;
            ledger.overtop_pairs[c][slot] += 1;
            ledger.overtopped_organic[c] += cover.material();
            ledger.runner_displaced[c] += 1;
        }
        let gi = if ground.get(gi).is_some_and(|g| g.site == d.site) {
            gi
        } else {
            provisioned_slot(config, ground, d.site, ledger)
        };
        let taken = find_stand(config, stands, d.site, place).is_ok()
            || born
                .iter()
                .any(|b| b.site == d.site && config.face_layer(b.species) == place);
        if taken {
            // Unreachable — `runner_target` skips occupied and claimed faces — and
            // harmless if that changes: the paid package is banked where it fell.
            if ground[gi].seeds.is_empty() {
                bank_wheel[check_phase(d.site, period) as usize].push(d.site);
            }
            add_cohort(
                &mut ground[gi],
                d.species,
                d.organic,
                d.mineral,
                tick,
                config.species(d.species),
            );
            ledger.seeds_landed[slot] += 1;
            continue;
        }
        let mut b = newborn(config, ledger, d.site, d.species, d.organic, d.mineral);
        b.last_step_tick = tick;
        let dsc = config.species(d.species);
        // Rootstock laid out of the water band ([`lays_rootstock`]) is born dormant: no
        // shoot, its leaf share kept as reserve for the shoots it sends up when the water
        // is right. A move inside the stand: no ledger line.
        let dormant = dsc.rootstock_after_s > 0.0 && !crate::step::in_water_band(&view, d.site, dsc);
        if dormant {
            b.reserve += std::mem::replace(&mut b.foliage, 0.0);
            b.layer_stock = [0.0; crate::MAX_FOLIAGE_LAYERS];
            b.cured = true;
            b.dry_s = 0.0;
        }
        // The parent feeds its daughter until it pays its own upkeep
        // ([`SpeciesConfig::runner_support_s`], `step::support_runners`); a dormant one
        // pays only its dormant upkeep, out of the reserve it was laid with.
        if !dormant && dsc.trophic == crate::Trophic::Photo && dsc.runner_support_s > 0.0 {
            b.support = Some(crate::Support {
                parent: d.donor,
                parent_site: d.origin,
                left_s: dsc.runner_support_s,
            });
        }
        born.push(b);
        ledger.establishments += 1;
        ledger.clonal_births[slot] += 1;
        deliveries.push(DeliveryReceipt {
            tick,
            donor: d.donor,
            species: d.species,
            recipient: d.site,
            organic: d.organic,
            mineral: d.mineral,
            origin: d.origin,
            via: Via::Runner,
        });
    }
    let sites: Vec<Site> = born.iter().map(|b| b.site).collect();
    let at = crate::step::insert_sorted_at(config, stands, born);
    crate::spread::inserted(spread_edits, stands, &at);
    crate::step::settle_places_at(config, stands, ledger, &sites, spread_edits);
}

/// Whether a runner of `species` may root on a face `cover` holds: the species roots
/// through covers ([`SpeciesConfig::runners_overtop`]), `cover` is a ground cover, and the
/// species' [`SpeciesConfig::overtop_covers`] names it (empty: any ground cover). Moss
/// never takes grass this way unless velvetpad's own list says so.
pub(crate) fn runner_may_take(config: &FloraConfig, species: Species, cover: Species) -> bool {
    let sc = config.species(species);
    sc.runners_overtop
        && cover != species
        && config.species(cover).ground_cover
        && (sc.overtop_covers.is_empty() || sc.overtop_covers.contains(&cover))
}

/// The face a runner roots on: one of the neighbouring columns' support faces within
/// `runner_reach` and within one voxel of the parent's height (a runner crawls; it does not
/// climb a cliff or drop off one), with no stand on it — or a ground cover the species may
/// root through ([`runner_may_take`]) — not claimed by another runner this tick, and
/// passing the species' predicate. Drawn uniformly from the parent's own stream; `None`
/// when there is no such face.
#[allow(clippy::too_many_arguments)]
/// The runner's target face, through the step's column index when there is one.
#[allow(clippy::too_many_arguments)]
fn runner_target_with(
    view: &VoxelView<'_>,
    config: &FloraConfig,
    sky: &mut Vec<(Site, f64)>,
    ground: &[Ground],
    stands: &crate::StandStore,
    claimed: &[Daughter],
    home: Site,
    species: Species,
    world_seed: u64,
    tick: u64,
    daylight: f64,
    canopy_refused: &mut u64,
    cols: Option<&crate::columns::StandColumns>,
    bed: Option<&LakeBed>,
) -> Option<Site> {
    use crate::columns::find as find_in;
    let sc = config.species(species);
    let c = view.config;
    let mut free: Vec<Site> = Vec::new();
    let reach = i64::from(sc.runner_reach);
    for z in c.wrap().z_span(home.z, reach as u32).iter() {
        for dx in -reach..=reach {
            if dx == 0 && z == home.z {
                continue;
            }
            let x = home.x as i64 + dx;
            let Some(site) = support_near(view, x, z as u32, home.y) else {
                continue;
            };
            // Only the runner's own place on the face: a turf runner roots beside a glowcap.
            let place = config.face_layer(species);
            let held = find_in(cols, config, stands, site, place).map(|si| stands[si].species);
            // A face holding two plants (CONTEST) takes no runner.
            let full = place == FaceLayer::Plant && find_in(cols, config, stands, site, FaceLayer::Under).is_some();
            if site == home
                || full
                || free.contains(&site)
                || held.is_some_and(|cover| !runner_may_take(config, species, cover))
                || claimed.iter().any(|d| d.site == site && config.face_layer(d.species) == place)
            {
                continue;
            }
            // The face's gates, then the canopy gate: a runner is not sent where the light
            // through the taller foliage (its parent's included) cannot pay its upkeep.
            match crate::step::establishes_with(view, sky, ground, stands, config, site, species, daylight, cols) {
                Establish::Yes => {}
                Establish::Canopy => {
                    *canopy_refused += 1;
                    continue;
                }
                // A rootstock species' runner lays dormant rootstock on the lake bed.
                Establish::Gates if lays_rootstock(view, bed, site, sc) => {}
                Establish::Gates => continue,
            }
            free.push(site);
        }
    }
    if free.is_empty() {
        return None;
    }
    let home_index = c.index(home.x as i64, home.y, home.z) as u64;
    Some(free[Rng::keyed(DOMAIN_RUNNER, world_seed, home_index, tick).below(free.len())])
}

/// [`highest_support`] where a seed, spore or litter may land: never a built wall or door
/// (colony P1, MAT-BUILT). A column topped by one is no landing, as a column with no
/// support face is not.
fn landing_support(view: &VoxelView<'_>, x: i64, z: u32) -> Option<Site> {
    highest_support(view, x, z).filter(|&s| !crate::step::built_site(view, s))
}

/// The support face in column `(x, z)` at `y`, or one voxel above or below it, never a built
/// one.
pub(crate) fn support_near(view: &VoxelView<'_>, x: i64, z: u32, y: u32) -> Option<Site> {
    let width = view.config.width as i64;
    [Some(y), y.checked_add(1), y.checked_sub(1)]
        .into_iter()
        .flatten()
        .find(|&yy| view.is_support(x, yy, z) && !view.material_at(x, yy, z).is_built())
        .map(|yy| Site {
            x: x.rem_euclid(width) as u32,
            y: yy,
            z,
        })
}

/// Where one seed goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Landing {
    /// Into the bank of this site.
    Bank(Site),
    /// Onto this site as litter: a spore or water seed that found no ground.
    Lost(Site),
    /// Nowhere this tick; the donor keeps the package.
    Retry,
}

/// Where one seed from a donor on `home` lands, by the species' [`Dispersal`] mode. Every
/// draw is keyed by the world's seed, the donor's site and the tick. `wood` is the
/// donor's: a crown-released WALD throws from its crown's height now.
#[allow(clippy::too_many_arguments)]
pub(crate) fn landing(
    view: &VoxelView<'_>,
    ground: &[Ground],
    config: &FloraConfig,
    sc: &SpeciesConfig,
    home: Site,
    wood: f64,
    world_seed: u64,
    tick: u64,
) -> Landing {
    let home_index = view.config.index(home.x as i64, home.y, home.z) as u64;
    match sc.dispersal {
        Dispersal::Drop => drop_target(view, sc.hop, home, world_seed, home_index, tick)
            .map_or(Landing::Retry, Landing::Bank),
        Dispersal::Wind => wind_target(view, config, sc.hop, home, world_seed, home_index, tick)
            .map_or(Landing::Retry, Landing::Bank),
        Dispersal::Spores => spore_target(view, ground, sc, home, world_seed, home_index, tick),
        Dispersal::Water => water_target(view, sc, home, world_seed, home_index, tick),
        Dispersal::Wald => wald_target(view, config, sc, home, wood, world_seed, home_index, tick)
            .map_or(Landing::Retry, Landing::Bank),
    }
}

/// **One WALD distance** (inverse Gaussian, mean `mean`, shape `shape`, both metres), by
/// Michael, Schucany and Haas (1976): `ν ~ N(0,1)`, `y = ν²`,
/// `x = μ + μ²y/(2λ) − μ/(2λ)·√(4μλy + μ²y²)`, then `x` with probability `μ/(μ + x)`, else
/// `μ²/x`. Zero for a non-positive mean or shape. Mean `μ`, variance `μ³/λ`.
pub(crate) fn wald_distance(rng: &mut Rng, mean: f64, shape: f64) -> f64 {
    if !(mean > 0.0 && shape > 0.0) {
        return 0.0;
    }
    let nu = standard_normal(rng);
    let y = nu * nu;
    let mu = mean;
    let x = mu + mu * mu * y / (2.0 * shape) - mu / (2.0 * shape) * (4.0 * mu * shape * y + mu * mu * y * y).sqrt();
    if rng.unit() * (mu + x) <= mu { x } else { mu * mu / x }
}

/// A standard normal draw (Box–Muller, one of the pair).
fn standard_normal(rng: &mut Rng) -> f64 {
    let u1 = 1.0 - rng.unit();
    let u2 = rng.unit();
    (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()
}

/// `ln Γ(x)` for `x > 0` (Lanczos, g = 7, nine terms): the Weibull's scale from its mean.
pub(crate) fn ln_gamma(x: f64) -> f64 {
    const G: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    if x < 0.5 {
        // Reflection.
        return (std::f64::consts::PI / (std::f64::consts::PI * x).sin()).ln() - ln_gamma(1.0 - x);
    }
    let x = x - 1.0;
    let mut a = G[0];
    let t = x + 7.5;
    for (i, g) in G.iter().enumerate().skip(1) {
        a += g / (x + i as f64);
    }
    0.5 * (std::f64::consts::TAU).ln() + (x + 0.5) * t.ln() - t + a.ln()
}

/// The Weibull scale whose mean is `mean` at shape `k`: `mean / Γ(1 + 1/k)`.
pub(crate) fn weibull_scale(mean: f64, k: f64) -> f64 {
    mean / ln_gamma(1.0 + 1.0 / k).exp()
}

/// **One burr's retention distance**, metres walked: a Weibull draw of mean `mean` and
/// shape `k` ([`SpeciesConfig::burr_retention_shape`]), `scale · (−ln U)^(1/k)`. Zero for a
/// non-positive mean or shape (it falls off at the first step).
pub(crate) fn retention_distance(rng: &mut Rng, mean: f64, k: f64) -> f64 {
    if !(mean > 0.0 && k > 0.0) {
        return 0.0;
    }
    let u = 1.0 - rng.unit();
    weibull_scale(mean, k) * (-u.ln()).powf(1.0 / k)
}

/// **WALD wind** ([`Dispersal::Wald`]): a [`wald_distance`] in metres, converted to whole
/// columns at the world's cell size, capped at the world's larger side, in a uniform
/// direction; wrapped on each periodic axis and reflected off a ring's z walls, onto the column's
/// highest support face, never the donor's own. Up to `wind_tries` draws.
#[allow(clippy::too_many_arguments)]
fn wald_target(
    view: &VoxelView<'_>,
    config: &FloraConfig,
    sc: &SpeciesConfig,
    home: Site,
    wood: f64,
    world_seed: u64,
    home_index: u64,
    tick: u64,
) -> Option<Site> {
    let c = view.config;
    let cap = f64::from(c.width.max(c.depth));
    let mut rng = Rng::keyed(DOMAIN_WIND, world_seed, home_index, tick);
    let (mean, shape) = sc.wald_kernel(wood, config.seed_wind_m_per_s, config.seed_eddy_ratio);
    for _ in 0..config.wind_tries {
        let (dx, dz) = wald_offset(&mut rng, mean, shape, c.voxel_m, cap);
        let z = c.wrap().z(home.z as i64 + dz).unwrap_or_else(|| reflect(home.z as i64 + dz, c.depth));
        if let Some(site) = landing_support(view, home.x as i64 + dx, z)
            && site != home
        {
            return Some(site);
        }
    }
    None
}

/// One WALD offset in whole columns (`voxel_m` the cell) for a kernel of `mean` and
/// `shape` metres ([`SpeciesConfig::wald_kernel`]), capped at `cap` columns; a seed that
/// would fall back on its own column lands one column out in its direction.
pub(crate) fn wald_offset(rng: &mut Rng, mean: f64, shape: f64, voxel_m: f64, cap: f64) -> (i64, i64) {
    let r = (wald_distance(rng, mean, shape) / voxel_m.max(1e-9)).min(cap);
    let theta = std::f64::consts::TAU * rng.unit();
    let (s, co) = theta.sin_cos();
    let (dx, dz) = ((r * co).round() as i64, (r * s).round() as i64);
    if (dx, dz) == (0, 0) {
        (co.round() as i64, s.round() as i64)
    } else {
        (dx, dz)
    }
}

/// **Drop**: the highest support face of each column within `hop` in `x` and `z` is a
/// candidate — one per column — and one is drawn uniformly. Never the donor's own site,
/// no habitat screening: the bank waits for the gap.
fn drop_target(
    view: &VoxelView<'_>,
    hop: u32,
    home: Site,
    world_seed: u64,
    home_index: u64,
    tick: u64,
) -> Option<Site> {
    let mut targets: Vec<Site> = Vec::new();
    let hop = hop as i64;
    for z in view.config.wrap().z_span(home.z, hop as u32).iter() {
        for dx in -hop..=hop {
            let Some(site) = landing_support(view, home.x as i64 + dx, z as u32) else {
                continue;
            };
            if site == home || targets.contains(&site) {
                continue;
            }
            targets.push(site);
        }
    }
    if targets.is_empty() {
        return None;
    }
    let mut rng = Rng::keyed(DOMAIN_DISPERSAL, world_seed, home_index, tick);
    Some(targets[rng.below(targets.len())])
}

/// One wind offset in whole columns: a Lomax (Pareto II) distance,
/// `P(R > r) = (1 + r/a)^-k`, with shape `k` [`FloraConfig::wind_shape`] and scale `a`
/// [`FloraConfig::wind_scale_hops`] hops (shipped 2 and 2.5: the median seed lands 1.04
/// hops out, 79 % within 3 hops, 4 % past 10), capped at `cap` columns, in a uniform
/// direction. A seed that would fall back on its own column lands one column out in the
/// same direction, so the offset is never `(0, 0)`.
pub(crate) fn wind_offset(rng: &mut Rng, config: &FloraConfig, hop: u32, cap: f64) -> (i64, i64) {
    let a = config.wind_scale_hops * f64::from(hop.max(1));
    let u = rng.unit();
    let r = (a * ((1.0 - u).powf(-1.0 / config.wind_shape) - 1.0)).min(cap);
    let theta = std::f64::consts::TAU * rng.unit();
    let (s, co) = theta.sin_cos();
    let (dx, dz) = ((r * co).round() as i64, (r * s).round() as i64);
    if (dx, dz) == (0, 0) {
        (co.round() as i64, s.round() as i64)
    } else {
        (dx, dz)
    }
}

/// `z` folded back into `0..depth` off the two walls: a seed blown past the edge of the
/// world bounces off the glass rather than piling up against it.
fn reflect(z: i64, depth: u32) -> u32 {
    let d = i64::from(depth);
    if d <= 1 {
        return 0;
    }
    let period = 2 * (d - 1);
    let m = z.rem_euclid(period);
    (if m < d { m } else { period - m }) as u32
}

/// **Wind**: a fat-tailed, isotropic distance ([`wind_offset`], capped at the world's
/// larger side), wrapped on the periodic axes and reflected off a ring's z walls, onto
/// the column's highest support face. No habitat screening, like a drop.
fn wind_target(
    view: &VoxelView<'_>,
    config: &FloraConfig,
    hop: u32,
    home: Site,
    world_seed: u64,
    home_index: u64,
    tick: u64,
) -> Option<Site> {
    let c = view.config;
    let cap = f64::from(c.width.max(c.depth));
    let mut rng = Rng::keyed(DOMAIN_WIND, world_seed, home_index, tick);
    for _ in 0..config.wind_tries {
        let (dx, dz) = wind_offset(&mut rng, config, hop, cap);
        let z = c.wrap().z(home.z as i64 + dz).unwrap_or_else(|| reflect(home.z as i64 + dz, c.depth));
        if let Some(site) = landing_support(view, home.x as i64 + dx, z)
            && site != home
        {
            return Some(site);
        }
    }
    None
}

/// Every gate but light: the ground a spore can wait on. Light is the bank's to wait for
/// — a spore rain falls in the shade too. Written as the predicate with the light gate
/// opened, so a gate added to [`Gates`] is read here without a second list of them.
fn ground_passes(view: &VoxelView<'_>, ground: &[Ground], site: Site, sc: &SpeciesConfig) -> bool {
    ground_gates(view, ground, site, sc).passes()
}

/// [`ground_passes`]'s reading. A species with a dark habitat reads the site's real sky,
/// because its darkness opens gates; every other species reads open sky, as it always
/// has, since its light gate is opened anyway.
fn ground_gates(view: &VoxelView<'_>, ground: &[Ground], site: Site, sc: &SpeciesConfig) -> Gates {
    let (dead_wood, litter) = substrate_pools_in_box(view, ground, site, sc);
    let sky = if sc.dark_sky_max > 0.0 {
        view.sky_visibility(site.x as i64, site.y, site.z)
    } else {
        1.0
    };
    let g = establishment_gates_with_sky(view, site, sc, sky, dead_wood, litter);
    Gates {
        light_ok: true,
        ..g
    }
}

/// [`ground_gates`]' `(passes, darkness)` for one spore face, read so that a face shut
/// whatever its sky never casts the sky ray (SPORE-PLAN: a cold sky read was about 40 of a
/// dark face's 46 µs, and nine faces in ten fail on their substrate alone).
///
/// The sky only reaches the gates through the face's darkness, and darkness only opens
/// them: the cave damp raises the water read ([`SpeciesConfig::damp_available`]) and the
/// legacy seep may open the substrate gate ([`crate::step::substrate_open`]); no gate
/// closes in the dark (the light gate is open here, as in [`ground_gates`]). So the gates
/// are read first at the face's darkest, no sky at all, and a face shut there is shut. The
/// verdict is [`ground_gates`]' to the bit, and so is the darkness of a face that passes; a
/// face that fails reads darkness 0, which [`spore_pick`] never weighs.
fn spore_gate(view: &VoxelView<'_>, ground: &[Ground], site: Site, sc: &SpeciesConfig) -> (bool, f64) {
    let (dead_wood, litter) = substrate_pools_in_box(view, ground, site, sc);
    // `darkness` falls as the sky rises, so no sky is the darkest a face can be.
    if !crate::step::substrate_open(sc, dead_wood, litter, sc.darkness(0.0)) {
        return (false, 0.0);
    }
    let gates = |sky: f64| Gates {
        light_ok: true,
        ..establishment_gates_with_sky(view, site, sc, sky, dead_wood, litter)
    };
    if !(sc.dark_sky_max > 0.0) {
        let g = gates(1.0);
        return (g.passes(), g.darkness);
    }
    if !gates(0.0).passes() {
        return (false, 0.0);
    }
    let g = gates(view.sky_visibility(site.x as i64, site.y, site.z));
    (g.passes(), g.darkness)
}

/// One spore landing read whole on the calling thread, as the plan reads it on the workers:
/// [`spore_tries`]' faces, each face's [`spore_gate`], then [`spore_pick`]. The landing
/// [`spore_target`] gives, without the sky ray of a face shut at any sky. The sweep reads a
/// planned landing again through this when litter has fallen within its reach since the plan;
/// through [`spore_target`]'s full gates that re-read cast the rays the plan had skipped
/// (measured: the sweep up 1.0 ms a tick on the day-12 world, more than the plan saved).
fn spore_reread(view: &VoxelView<'_>, ground: &[Ground], sc: &SpeciesConfig, home: Site, world_seed: u64, tick: u64) -> Landing {
    let tries = spore_tries(view, sc, home, world_seed, tick);
    let gates: Vec<(bool, f64)> = tries.cands.iter().map(|&(site, _)| spore_gate(view, ground, site, sc)).collect();
    spore_pick(tries, &gates, sc.dark_spore_bias)
}

/// **Spores**: up to [`SpeciesConfig::spore_tries`] columns drawn uniformly within `hop` — a spore
/// species' `hop` is its wide radius — and the spore lands on the first whose highest
/// support face passes the species' ground gates ([`ground_passes`]). The rain that finds
/// none is litter on the last face it tried.
fn spore_target(
    view: &VoxelView<'_>,
    ground: &[Ground],
    sc: &SpeciesConfig,
    home: Site,
    world_seed: u64,
    home_index: u64,
    tick: u64,
) -> Landing {
    if sc.dark_spore_bias > 0.0 && sc.dark_sky_max > 0.0 {
        return dark_spore_target(view, ground, sc, home, world_seed, home_index, tick);
    }
    let c = view.config;
    let hop = sc.hop as i64;
    let span = (2 * hop + 1) as usize;
    let mut rng = Rng::keyed(DOMAIN_SPORES, world_seed, home_index, tick);
    let mut last = None;
    for _ in 0..sc.spore_tries.max(1) {
        let dx = rng.below(span) as i64 - hop;
        let dz = rng.below(span) as i64 - hop;
        let z = home.z as i64 + dz;
        if (dx, dz) == (0, 0) {
            continue;
        }
        let Some(z) = c.wrap().z(z) else { continue };
        let Some(site) = landing_support(view, home.x as i64 + dx, z as u32) else {
            continue;
        };
        if site == home {
            continue;
        }
        last = Some(site);
        if ground_passes(view, ground, site, sc) {
            return Landing::Bank(site);
        }
    }
    last.map_or(Landing::Retry, Landing::Lost)
}

/// **Spores that favour the dark** ([`SpeciesConfig::dark_spore_bias`] above 0): the same
/// column draws as [`spore_target`], but every try's candidates are gathered before one is
/// picked, each weighed by its darkness. A column's highest support face weighs
/// `1 + bias · darkness`; a support face **under a roof** in the same column — a cave or
/// overhang floor, which the undarkened rain never reaches — weighs `bias · darkness`,
/// when it is dark at all and within `hop` rows of the donor's own face. Only candidates
/// whose ground passes ([`ground_passes`]) are weighed; one is drawn from the same keyed
/// stream. With none, the rain is litter on the last highest face tried, as before.
fn dark_spore_target(
    view: &VoxelView<'_>,
    ground: &[Ground],
    sc: &SpeciesConfig,
    home: Site,
    world_seed: u64,
    home_index: u64,
    tick: u64,
) -> Landing {
    let c = view.config;
    let hop = sc.hop as i64;
    let span = (2 * hop + 1) as usize;
    let bias = sc.dark_spore_bias;
    let mut rng = Rng::keyed(DOMAIN_SPORES, world_seed, home_index, tick);
    let mut last = None;
    let mut weighed: Vec<(Site, f64)> = Vec::new();
    for _ in 0..sc.spore_tries.max(1) {
        let dx = rng.below(span) as i64 - hop;
        let dz = rng.below(span) as i64 - hop;
        let z = home.z as i64 + dz;
        if (dx, dz) == (0, 0) {
            continue;
        }
        let Some(z) = c.wrap().z(z) else { continue };
        let (x, z) = (home.x as i64 + dx, z as u32);
        let Some(top) = landing_support(view, x, z) else {
            continue;
        };
        if top != home {
            last = Some(top);
            let g = ground_gates(view, ground, top, sc);
            if g.passes() {
                weighed.push((top, 1.0 + bias * g.darkness));
            }
        }
        for y in view.supports_in_column(x, z) {
            if y >= top.y || (i64::from(y) - i64::from(home.y)).abs() > hop {
                continue;
            }
            let site = Site { x: top.x, y, z };
            if site == home {
                continue;
            }
            let g = ground_gates(view, ground, site, sc);
            if g.darkness > 0.0 && g.passes() {
                weighed.push((site, bias * g.darkness));
            }
        }
    }
    let total: f64 = weighed.iter().map(|w| w.1).sum();
    if !(total > 0.0) {
        return last.map_or(Landing::Retry, Landing::Lost);
    }
    let mut pick = rng.unit() * total;
    for &(site, w) in &weighed {
        if pick < w {
            return Landing::Bank(site);
        }
        pick -= w;
    }
    Landing::Bank(weighed[weighed.len() - 1].0)
}

/// A standing-water margin for this species: settled standing water on the face or beside
/// it ([`standing_water_beside`]), and the face itself no deeper under it than the species
/// can stand in — the bank and the shallows, not the middle of the lake.
pub(crate) fn is_margin(view: &VoxelView<'_>, site: Site, sc: &SpeciesConfig) -> bool {
    standing_water_beside(view, site) > 0.0
        && view.standing_depth_m(site.x as i64, site.y, site.z) <= sc.drown_depth_m
}

/// **Water**: every column within `hop` — a water species' `hop` is its wide radius — whose
/// highest support face is a margin ([`is_margin`]) is a candidate, and the seed goes
/// **downhill first**: one drawn uniformly among the margins at or below the donor's own
/// face, and among the higher ones only if there are none. With no margin in reach the
/// seed is litter on the donor's own face.
fn water_target(
    view: &VoxelView<'_>,
    sc: &SpeciesConfig,
    home: Site,
    world_seed: u64,
    home_index: u64,
    tick: u64,
) -> Landing {
    let c = view.config;
    let hop = sc.hop as i64;
    let (mut down, mut up): (Vec<Site>, Vec<Site>) = (Vec::new(), Vec::new());
    for z in c.wrap().z_span(home.z, hop as u32).iter() {
        for dx in -hop..=hop {
            let Some(site) = landing_support(view, home.x as i64 + dx, z as u32) else {
                continue;
            };
            if site == home || !is_margin(view, site, sc) {
                continue;
            }
            let side = if site.y <= home.y { &mut down } else { &mut up };
            if !side.contains(&site) {
                side.push(site);
            }
        }
    }
    let pool = if down.is_empty() { &up } else { &down };
    if pool.is_empty() {
        return Landing::Lost(home);
    }
    let mut rng = Rng::keyed(DOMAIN_WATER, world_seed, home_index, tick);
    Landing::Bank(pool[rng.below(pool.len())])
}

// ------------------------------------------------------------------- burrs (epizoochory)

/// The horizontal distance between two body positions, metres, on the world's periodic axes.
fn walked(a: &CarrierMark, c: &Carrier, wrap: cubarium_voxel::WrapM) -> f64 {
    let ring_m = wrap.x_m;
    let mut dx = (c.x_m - a.x_m).abs();
    if ring_m > 0.0 {
        dx %= ring_m;
        dx = dx.min(ring_m - dx);
    }
    let dz = wrap.delta((a.x_m, a.z_m), (c.x_m, c.z_m)).1;
    (dx * dx + dz * dz).sqrt()
}

/// Drop one burr into the bank at `site`: the arrival bin of this tick, the site on the
/// check wheel, a receipt ([`Via::Burr`]). A field species' burr (GROUNDCOVER-2) lands as
/// the face's seed density instead.
#[allow(clippy::too_many_arguments)]
fn drop_burr(
    config: &FloraConfig,
    tick: u64,
    ground: &mut Vec<Ground>,
    field: &mut crate::GroundCover,
    ledger: &mut FloraLedger,
    bank_wheel: &mut [crate::spread::SeedBucket],
    deliveries: &mut Vec<DeliveryReceipt>,
    burr: &Burr,
    site: Site,
) {
    let sc = config.species(burr.species);
    let gi = provisioned_slot(config, ground, site, ledger);
    if crate::groundcover::in_field(config, burr.species) {
        crate::groundcover_spread::add_seed(field, site, burr.species, burr.organic, burr.mineral);
    } else {
        if ground[gi].seeds.is_empty() && !bank_wheel.is_empty() {
            let period = bank_wheel.len() as u64;
            bank_wheel[check_phase(site, period) as usize].push(site);
        }
        add_cohort(&mut ground[gi], burr.species, burr.organic, burr.mineral, tick, sc);
    }
    ledger.seeds_landed[burr.species.index()] += 1;
    deliveries.push(DeliveryReceipt {
        tick,
        donor: burr.donor,
        species: burr.species,
        recipient: site,
        organic: burr.organic,
        mineral: burr.mineral,
        origin: burr.from,
        via: Via::Burr,
    });
}

/// **Burrs** ([`Flora::carry_burrs`]), once per animal tick, carriers in id order:
///
/// 1. a carrier marked last time and absent now has died or left the world: every burr it
///    carried drops into the bank of its **last** face (its carcass's);
/// 2. each burr of a present carrier adds the distance its carrier walked since the last
///    pass, and one that has walked its drawn retention distance drops into the bank of
///    the face the carrier stands over now;
/// 3. a carrier that has stepped onto a new face, **on the ground**, with coat factor
///    `coat` and room under [`FloraConfig::burr_cap`], meets the stand on that face: a
///    donor (`wood ≥ donor_min`, not cured) of a species with a positive
///    [`SpeciesConfig::burr_pickup`] sheds one seed onto it with probability
///    `min(1, burr_pickup · coat)` — one whole package paid out of its parcel and then its
///    reserve above the donor floor, construction respired as a parcel's is — with a
///    retention distance drawn from its species' Weibull.
///
/// A dropped seed then waits in the bank and germinates only through its species' own
/// gates. Nothing crosses the layer's boundary: a burr is this layer's material
/// throughout ([`FloraView::organic`] counts it).
pub(crate) fn carry_burrs(flora: &mut Flora, world: &World, carriers: &[Carrier]) {
    ensure_wheel(flora);
    let view = world.view();
    let wrap = view.config.wrap_m();
    let world_seed = view.config.seed;
    let Flora {
        config,
        tick,
        stands,
        ground,
        ledger,
        deliveries,
        bank_wheel,
        burrs,
        burr_marks,
        field,
        crowns,
        ..
    } = flora;
    let touched = &mut crowns.touched;
    let tick = *tick;
    let mut present: Vec<&Carrier> = carriers.iter().collect();
    present.sort_by_key(|c| c.id);

    // 1. Carriers gone since the last pass.
    if !burrs.is_empty() {
        let mut kept = Vec::with_capacity(burrs.len());
        for b in std::mem::take(&mut **burrs) {
            if present.binary_search_by_key(&b.carrier, |c| c.id).is_ok() {
                kept.push(b);
                continue;
            }
            let Ok(mi) = burr_marks.binary_search_by_key(&b.carrier, |m| m.id) else {
                kept.push(b);
                continue;
            };
            let site = burr_marks[mi].site;
            let k = b.species.index();
            ledger.burrs_dropped_at_carcass[k] += 1;
            ledger.burr_carcass_organic[k] += b.organic;
            touched.ground(site);
            drop_burr(config, tick, ground, field, ledger, bank_wheel, deliveries, &b, site);
        }
        **burrs = kept;
    }

    let mut marks: Vec<CarrierMark> = Vec::with_capacity(present.len());
    for c in present {
        let last = burr_marks
            .binary_search_by_key(&c.id, |m| m.id)
            .ok()
            .map(|mi| burr_marks[mi]);
        marks.push(CarrierMark {
            id: c.id,
            site: c.site,
            x_m: c.x_m,
            z_m: c.z_m,
        });
        let Some(last) = last else {
            continue;
        };
        // 2. Retention: the distance walked, and the burrs that have walked theirs.
        let moved = walked(&last, c, wrap);
        let mut carried = 0u32;
        if moved > 0.0 || burrs.iter().any(|b| b.carrier == c.id && b.walked_m >= b.hold_m) {
            let mut kept = Vec::with_capacity(burrs.len());
            for mut b in std::mem::take(&mut **burrs) {
                if b.carrier != c.id {
                    kept.push(b);
                    continue;
                }
                b.walked_m += moved;
                if b.walked_m >= b.hold_m {
                    let k = b.species.index();
                    ledger.burrs_dropped[k] += 1;
                    ledger.burr_dropped_organic[k] += b.organic;
                    touched.ground(c.site);
                    drop_burr(config, tick, ground, field, ledger, bank_wheel, deliveries, &b, c.site);
                } else {
                    kept.push(b);
                }
            }
            **burrs = kept;
        }
        carried += burrs.iter().filter(|b| b.carrier == c.id).count() as u32;
        // 3. Pickup, on a step onto a new face.
        if c.site == last.site || !c.grounded || !(c.coat > 0.0) || carried >= config.burr_cap {
            continue;
        }
        // A burr is a plant's: the face's plant is the donor — the top one, or the cover
        // beneath a crown when it is the one bearing burrs (CONTEST).
        let Some(si) = [FaceLayer::Plant, FaceLayer::Under]
            .into_iter()
            .filter_map(|p| find_stand(config, stands, c.site, p).ok())
            .find(|&si| config.species(stands[si].species).burr_pickup > 0.0)
        else {
            // The ground-cover field's donor (GROUNDCOVER-2): a green stock over
            // `donor_min` per face sheds a burr with `burr_pickup · coat · cover`.
            let Some((j, cover)) = crate::groundcover_spread::burr_donor(config, field, c.site) else {
                continue;
            };
            let species = field.cell_at(c.site).map(|cell| cell.stocks[j].species);
            let Some(sc) = species.map(|s| config.species(s)) else {
                continue;
            };
            let mut rng = Rng::keyed(DOMAIN_BURR, world_seed, c.id, tick);
            if rng.unit() >= (sc.burr_pickup * c.coat * cover).min(1.0) {
                continue;
            }
            let (mean, shape) = (sc.burr_retention_mean_m, sc.burr_retention_shape);
            let Some((species, organic, mineral)) =
                crate::groundcover_spread::burr_package(config, field, ledger, c.site, j)
            else {
                continue;
            };
            let k = species.index();
            ledger.burrs_picked[k] += 1;
            ledger.burr_picked_organic[k] += organic;
            let site_index = view.config.index(c.site.x as i64, c.site.y, c.site.z) as u64;
            let mut hold = Rng::keyed(DOMAIN_BURR_HOLD, world_seed, c.id ^ site_index.rotate_left(32), tick);
            burrs.push(Burr {
                carrier: c.id,
                species,
                organic,
                mineral,
                donor: u64::MAX,
                from: c.site,
                picked_tick: tick,
                hold_m: retention_distance(&mut hold, mean, shape),
                walked_m: 0.0,
            });
            continue;
        };
        let sc = config.species(stands[si].species);
        let donor = stands[si];
        if !(sc.burr_pickup > 0.0) || donor.cured || donor.wood < sc.donor_min {
            continue;
        }
        let mut rng = Rng::keyed(DOMAIN_BURR, world_seed, c.id, tick);
        if rng.unit() >= (sc.burr_pickup * c.coat).min(1.0) {
            continue;
        }
        let package = package_of(sc);
        if !(package > 0.0) {
            continue;
        }
        // Funded as a parcel is: what the parcel lacks, gross of construction, out of the
        // reserve above the donor floor — or no seed at all.
        let build = 1.0 + sc.build;
        let lack = (package - donor.parcel).max(0.0);
        let gross = lack * build;
        let floor = sc.donor_reserve_floor * sc.reserve_cap * donor.wood;
        if donor.reserve - floor < gross {
            continue;
        }
        let e_v = sc.energy_density;
        let k = donor.species.index();
        touched.stand(si);
        let s = &mut stands[si];
        if gross > 0.0 {
            s.reserve -= gross;
            s.parcel += lack;
            ledger.propagule_funded[k] += lack;
            ledger.respired_out += gross - lack;
            ledger.heat_out += e_v * (gross - lack);
        }
        let before = s.material();
        s.parcel = (s.parcel - package).max(0.0);
        let mineral = pull_mineral(s, before, package);
        ledger.propagule_landed[k] += package;
        ledger.burrs_picked[k] += 1;
        ledger.burr_picked_organic[k] += package;
        let site_index = view.config.index(c.site.x as i64, c.site.y, c.site.z) as u64;
        let mut hold = Rng::keyed(DOMAIN_BURR_HOLD, world_seed, c.id ^ site_index.rotate_left(32), tick);
        burrs.push(Burr {
            carrier: c.id,
            species: donor.species,
            organic: package,
            mineral,
            donor: donor.id,
            from: donor.site,
            picked_tick: tick,
            hold_m: retention_distance(&mut hold, sc.burr_retention_mean_m, sc.burr_retention_shape),
            walked_m: 0.0,
        });
    }
    *burr_marks = marks;
}

#[cfg(test)]
#[path = "seed_binomial_tests.rs"]
mod seed_binomial_tests;

#[cfg(test)]
#[path = "seed_propagate_independent_tests.rs"]
mod seed_propagate_independent_tests;

#[cfg(test)]
#[path = "seed_propagate_tests.rs"]
mod seed_propagate_tests;

#[cfg(test)]
#[path = "spore_gate_indep_tests.rs"]
mod spore_gate_indep_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::step::{DOMAIN_WIND, Rng, establishment_gates};
    use crate::{Dispersal, Flora, FloraConfig, Ground, SeedCohort, Site, Species, SpeciesConfig};
    use cubarium_voxel::DT;
    use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

    const HOUR_TICKS: u64 = 3600 * cubarium_voxel::TICK_HZ as u64;

    /// `width × depth` columns of 1 m voxels: bedrock at `y = 0`, soil at `y = 1..=2`
    /// holding `pore` of its capacity, air above, no rain. Every column's support face is
    /// `y = 2`, in open sky.
    fn slab(width: u32, depth: u32, pore: f64) -> World {
        let config = VoxelConfig {
            width,
            height: 8,
            depth,
            voxel_m: 1.0,
            seed: 5,
            rain_m_per_s: 0.0,
            ..VoxelConfig::default()
        };
        let mut w = World::empty(config);
        for z in 0..depth {
            for x in 0..width as i64 {
                for y in 1..=2u32 {
                    soil(&mut w, x, y, z, pore);
                }
            }
        }
        w
    }

    /// One air voxel turned to soil holding `pore` of its capacity: water in first, then
    /// the conversion, so nothing is displaced.
    fn soil(w: &mut World, x: i64, y: u32, z: u32, pore: f64) {
        let want =
            pore * w.config().materials.pore_capacity(Material::Soil) * w.config().voxel_volume();
        if want > 0.0 {
            w.apply(WorldCommand::AddWater {
                x,
                y,
                z,
                volume_m3: want,
            });
        }
        w.apply(WorldCommand::SetMaterial {
            x,
            y,
            z,
            material: Material::Soil,
        });
    }

    /// Raise one column's two soil voxels to `pore`: the gate opening. Each voxel is
    /// turned to air (its pore water becomes free water in the cell), topped up, and
    /// turned back.
    fn wet(w: &mut World, x: i64, z: u32, pore: f64) {
        let cap = w.config().materials.pore_capacity(Material::Soil) * w.config().voxel_volume();
        for y in 1..=2u32 {
            let add = (pore - w.view().pore_at(x, y, z)) * cap;
            assert!(add >= 0.0, "wet only raises the water");
            w.apply(WorldCommand::SetMaterial {
                x,
                y,
                z,
                material: Material::Air,
            });
            w.apply(WorldCommand::AddWater {
                x,
                y,
                z,
                volume_m3: add,
            });
            w.apply(WorldCommand::SetMaterial {
                x,
                y,
                z,
                material: Material::Soil,
            });
        }
        assert!((w.view().pore_at(x, 2, z) - pore).abs() < 1e-9);
    }

    fn residuals(flora: &Flora) -> (f64, f64, f64) {
        let v = flora.view();
        (
            v.organic() - v.ledger.expected_organic(),
            v.mineral() - v.ledger.expected_mineral(),
            v.energy() - v.ledger.expected_energy(),
        )
    }

    fn assert_conserved(flora: &Flora, when: &str) {
        let v = flora.view();
        let (o, n, e) = residuals(flora);
        assert!(
            o.abs() <= 1e-9 * v.organic().max(1.0),
            "{when}: organic {o}"
        );
        assert!(
            n.abs() <= 1e-9 * v.mineral().max(1.0),
            "{when}: mineral {n}"
        );
        assert!(e.abs() <= 1e-9 * v.energy().max(1.0), "{when}: energy {e}");
    }

    /// `n` whole seeds of `species` banked on `site` in one bin opening now, booked as
    /// seeded material the way a founder is, and put on the check wheel.
    fn inject(flora: &mut Flora, site: Site, species: Species, n: u64) {
        let sc = flora.config.species(species).clone();
        let organic = n as f64 * package_of(&sc);
        let mineral = sc.n_tissue * organic;
        let gi = match flora.ground.binary_search_by_key(&site, |g| g.site) {
            Ok(i) => i,
            Err(i) => {
                flora.ground.insert(i, Ground::new(site, 1.0));
                flora.ledger.seeded_mineral_in += 1.0;
                i
            }
        };
        let g = &mut flora.ground[gi];
        g.seeds.push(SeedCohort {
            species,
            organic,
            mineral,
            bin_start_tick: flora.tick,
        });
        g.seeds.sort_by_key(|c| (c.species, c.bin_start_tick));
        flora.ledger.seeded_organic_in += organic;
        flora.ledger.seeded_mineral_in += mineral;
        flora.ledger.seeded_energy_in += sc.energy_density * organic;
        schedule(flora, site);
    }

    /// The default check period, which every fixture here runs on.
    const PERIOD: u64 = 600;

    /// The first tick after `after` on which `site` is checked.
    fn next_check(site: Site, after: u64) -> u64 {
        let phase = check_phase(site, PERIOD);
        let t = after - after % PERIOD + phase;
        if t > after { t } else { t + PERIOD }
    }

    /// Step the plant layer (not the world) until its clock reads `tick`.
    fn run_to(flora: &mut Flora, world: &mut World, tick: u64) {
        assert!(flora.tick <= tick);
        while flora.tick < tick {
            flora.step(world);
        }
    }

    fn whole_seeds(flora: &Flora, site: Site, species: Species) -> f64 {
        let package = package_of(flora.config.species(species));
        flora
            .view()
            .ground_at(site)
            .map_or(0.0, |g| g.seed_organic(species) / package)
    }

    #[cfg(feature = "parallel")]
    #[test]
    fn only_a_reachable_seedling_needs_a_neighbour_published() {
        use crate::par_finish_bank_indep_tests::{FLOWER, face, floor, knobs, land, plant};
        let world = floor(8, 8);
        let mut config = knobs(&world);
        let flower = config.species_mut(FLOWER);
        flower.ground_cover = false;
        flower.establish_light_margin = 1.0;
        flower.crown_radius_m = [world.config().voxel_m; 2];
        for stage in &mut flower.profile {
            stage.height_m_max = None;
            for layer in &mut stage.layers {
                layer.radius = 1.0;
                layer.band = [0.0, 1.0];
            }
        }
        let mut f = Flora::new(config);
        let source = face(0, 0);
        let edge = face(7, 0);
        let diagonal = face(7, 7);
        let higher = Site { y: edge.y + 1, ..edge };
        let blocked = face(0, 1);
        plant(&mut f, &world, blocked, FLOWER);
        for site in [source, edge, diagonal, higher, blocked] {
            land(&mut f, site, FLOWER, 1.0);
        }
        let mut pending = PendingBirths::default();
        pending.push(&f.config, &f.stands, world.config().voxel_m, newborn_stand(&f.config, source, FLOWER));
        let needs = |site, daylight| {
            let gi = f.ground.binary_search_by_key(&site, |g| g.site).unwrap();
            pending.visible_to(&f, &world.view(), &[gi], daylight, None)
        };
        assert!(needs(source, 0.0)); // Occupancy even at night.
        assert!(needs(edge, 1.0)); // Equal tops at the disc's edge across the seam.
        assert!(!needs(edge, 0.0));
        assert!(!needs(diagonal, 1.0));
        assert!(!needs(higher, 1.0));
        assert!(!needs(blocked, 1.0));
    }

    #[cfg(feature = "parallel")]
    #[test]
    fn the_next_draw_sees_a_changed_crown_at_its_edge_and_batches_just_outside() {
        use crate::par_finish_bank_indep_tests::{FLOWER, TURF, face, floor, knobs, land, plant, stand};
        let world = floor(8, 4);
        let (source, receiver) = (face(0, 1), face(6, 1)); // Two columns across the seam.
        let tree = Species::Umbrellafrond;
        for (radius, edge) in [(2.0, true), (1.75, false)] {
            let mut c = knobs(&world);
            c.light_extinction_k = 1e6;
            // A much wider species exists but never grows here.
            c.species_mut(Species::Vaulttree).crown_radius_m = [2.0; 2];
            let cover = c.species_mut(tree);
            cover.ground_cover = true;
            cover.falls = false;
            cover.crown_height_m = [1.0; 2];
            cover.crown_radius_m = [4.0 * world.config().voxel_m; 2];
            for stage in &mut cover.profile {
                stage.height_m_max = None;
                for layer in &mut stage.layers {
                    layer.radius = radius / 4.0;
                }
            }
            let turf = c.species_mut(TURF);
            turf.crown_radius_m = [0.0; 2];
            turf.overtop_per_check = 1.0;
            turf.overtop_covers = vec![tree];
            let flower = c.species_mut(FLOWER);
            flower.establish_light_margin = 1e-12;
            flower.wilt_water = 0.0;
            flower.full_water = 0.0;
            for removing in [false, true] {
                let mut f = Flora::new(c.clone());
                if removing {
                    plant(&mut f, &world, source, tree);
                }
                let winner = if removing { TURF } else { tree };
                land(&mut f, source, winner, 1.0);
                land(&mut f, receiver, FLOWER, 1.0);
                // Schedule the two draws explicitly, independent of the site's phase hash.
                f.bank_wheel = vec![Default::default(), Default::default()];
                f.bank_wheel[1].push(source);
                f.bank_wheel[0].push(receiver);
                f.tick = 2;
                let mut pending = PendingBirths::default();
                for tick in 1..=2 {
                    seed_bank_at_with(&mut f, &world, tick, false, &Active::all(), None, None, &mut pending, 1);
                }
                // Only an edge read needs the first birth published before the second draw.
                assert_eq!(stand(&f, source, winner), edge, "radius {radius}, removing {removing}");
                pending.publish(&mut f, None);
                assert!(stand(&f, source, winner));
                assert_eq!(stand(&f, source, tree), !removing);
                assert_eq!(stand(&f, receiver, FLOWER), removing || !edge);
                assert_conserved(&f, "crown edge");
            }
        }
    }

    #[cfg(feature = "parallel")]
    #[test]
    #[ignore = "MYC-CLEAN: glowcap stands removed"]
    fn rain_end_revisits_a_shaded_corner_after_its_cover_dies_in_the_same_draw() {
        use crate::par_finish_bank_indep_tests::{FLOWER, FUNGUS, TURF, face, floor, knobs, land, plant, stand};
        let world = floor(4, 5);
        let (source, corner) = (face(0, 0), face(3, 4));
        // Both draw on tick 1. Tick 2 has no scheduled sites to force a merge.
        assert_eq!((check_phase(source, 2), check_phase(corner, 2)), (1, 1));
        let mut c = knobs(&world);
        c.light_extinction_k = 1e6;
        let tree = Species::Umbrellafrond;
        let cover = c.species_mut(tree);
        cover.ground_cover = true;
        cover.falls = false;
        cover.crown_radius_m = [1.0; 2];
        cover.crown_height_m = [1.0; 2];
        let turf = c.species_mut(TURF);
        turf.crown_radius_m = [0.0; 2];
        turf.overtop_per_check = 1.0;
        turf.overtop_covers = vec![tree];
        let flower = c.species_mut(FLOWER);
        flower.establish_light_margin = 1e-12;
        flower.wilt_water = 0.0;
        flower.full_water = 0.0;
        let mut base = Flora::new(c);
        plant(&mut base, &world, source, tree);
        base.config.species_mut(FUNGUS).establish_substrate_min = base.stands[0].wood / 2.0;
        land(&mut base, source, TURF, 1.0);
        land(&mut base, corner, FLOWER, 1.0);
        land(&mut base, corner, FUNGUS, 1.0);
        base.tick = 2;
        for rain_end in [false, true] {
            let mut f = base.clone();
            f.was_raining = rain_end;
            crate::step::with_test_pieces(false, 1, || seed_bank(&mut f, &world, 2, &Active::all(), None, 2));
            // The corner first sees the live tree. Only a rain-end draw sees
            // the newly opened sky and the dead wood across both seams.
            assert!(stand(&f, source, TURF));
            assert_eq!(f.ledger.canopy_refused[FLOWER.index()], 1);
            for species in [FLOWER, FUNGUS] {
                assert_eq!(stand(&f, corner, species), rain_end);
                assert_eq!(whole_seeds(&f, corner, species), if rain_end { 0.0 } else { 1.0 });
            }
            assert_conserved(&f, "rain-end draw");
        }
    }

    #[cfg(feature = "parallel")]
    #[test]
    #[ignore = "MYC-CLEAN: glowcap stands removed"]
    fn replacing_adjacent_covers_books_both_places_and_deaths_in_site_order() {
        use crate::columns::StandColumns;
        use crate::par_finish_bank_indep_tests::{FUNGUS, TURF, face, floor, knobs, land, plant};
        let world = floor(4, 4);
        let mut c = knobs(&world);
        c.seed_check_s = DT;
        c.species_mut(TURF).overtop_per_check = 1.0;
        c.species_mut(TURF).overtop_covers = vec![Species::Velvetpad];
        c.species_mut(FUNGUS).establish_substrate_min = 0.0;
        let mut f = Flora::new(c);
        // Reverse input order. Each place retains a second seed for the recheck.
        for site in [face(1, 2), face(1, 1)] {
            plant(&mut f, &world, site, Species::Velvetpad);
            land(&mut f, site, FUNGUS, 2.0);
            land(&mut f, site, TURF, 2.0);
        }
        let covers = f.stands.clone();
        let first = f.ledger.births;
        let mut cols = StandColumns::build(&f.stands, 4, 4).unwrap();
        f.tick = 2;
        seed_bank(&mut f, &world, 2, &Active::all(), Some(&mut cols), 1);
        assert_eq!(f.death_log.len(), 2);
        assert_eq!(f.stands.len(), 4);
        for (i, cover) in covers.iter().enumerate() {
            assert_eq!(f.death_log[i], DeathRecord {
                id: cover.id, site: cover.site, species: cover.species, cause: DeathCause::Overtopped,
            });
            assert_eq!(f.view().ground_at(cover.site).unwrap().dead_wood, cover.wood);
            for (j, species) in [TURF, FUNGUS].into_iter().enumerate() {
                let k = 2 * i + j;
                let b = &f.stands[k];
                assert_eq!((b.site, b.species, b.id), (cover.site, species, first + k as u64));
                assert_eq!(whole_seeds(&f, cover.site, species), 1.0);
            }
        }
        assert_eq!(cols, StandColumns::build(&f.stands, 4, 4).unwrap());
        assert_conserved(&f, "simultaneous cover replacements");
    }

    #[cfg(feature = "parallel")]
    #[test]
    fn two_slots_share_one_merge_until_a_recheck_or_rain_and_match_immediate_edits() {
        use crate::columns::StandColumns;
        use crate::par_finish_bank_indep_tests::{TURF, face, floor, knobs, land, plant};
        use crate::spread::StandEdits;
        let world = floor(16, 8);
        let mut c = knobs(&world);
        let tree = Species::Umbrellafrond;
        c.species_mut(tree).ground_cover = true;
        c.species_mut(tree).falls = false;
        c.species_mut(TURF).overtop_per_check = 1.0;
        c.species_mut(TURF).overtop_covers = vec![tree];
        // Two covers fall in reverse row order, with an untouched row between them
        // and another after both. A second package stays to test the new occupant.
        let at = |xs: std::ops::Range<u32>, phase| xs.flat_map(|x| (0..8).map(move |z| face(x, z)))
            .find(|&s| check_phase(s, 2) == phase).unwrap();
        let first = at(9..14, 1);
        let second = at(0..6, 0);
        let mut base = Flora::new(c);
        for site in [second, face(7, 4), first, face(15, 4)] {
            plant(&mut base, &world, site, tree);
        }
        for site in [first, second] {
            land(&mut base, site, TURF, 2.0);
        }
        base.tick = 3;
        let act = Active::all();
        for rain in [false, true] {
            let run = |serial| {
                let mut f = base.clone();
                f.trace_attempts(Some(TURF));
                f.spread_edits = Some(StandEdits::new(&act, &f.stands));
                let mut cols = StandColumns::build(&f.stands, 16, 8).unwrap();
                let mut pending = PendingBirths::default();
                crate::step::with_test_pieces(serial, 1, || {
                    for tick in 1..=3 {
                        seed_bank_at_with(&mut f, &world, tick, tick == 3 && rain, &act, Some(&mut cols), None, &mut pending, 1);
                        if tick == 2 && !serial {
                            assert_eq!(pending.gone, [2, 0]);
                            assert_eq!(pending.born.iter().map(|b| b.site).collect::<Vec<_>>(), [first, second]);
                        }
                    }
                });
                assert!(pending.born.is_empty());
                assert_eq!(cols, StandColumns::build(&f.stands, 16, 8).unwrap());
                assert_eq!(f.ledger.overtopped[tree.index()], 2);
                assert_eq!(f.ledger.seeds_germinated[TURF.index()], 2);
                f
            };
            let (plain, got) = (run(true), run(false));
            assert!(crate::snapshot::encode(&plain) == crate::snapshot::encode(&got));
            assert_eq!(plain.sky, got.sky);
            assert_eq!(plain.death_log, got.death_log);
            assert_eq!(plain.attempts.unwrap().sites, got.attempts.unwrap().sites);
            let (a, b) = (plain.spread_edits.unwrap(), got.spread_edits.unwrap());
            assert_eq!(a.mine, b.mine);
            assert_eq!(a.structural, b.structural);
            assert_eq!(a.splices, b.splices);
        }
    }

    #[test]
    fn plant_steps_match_with_column_index_off_and_settle_after_births_and_deaths() {
        use crate::{ColumnIndex, FaceLayer};

        // Explicit clocks and permissive germination gates: three plant steps,
        // each spanning four seed-bank ticks, on hand-built wet soil.
        let mut config = FloraConfig::for_voxel_size(1.0);
        config.step_every = 4;
        config.seed_check_s = DT;
        // Arm on the first bank tick and sprout on the second, exercising a
        // touched-face update after the initial full settling pass.
        config.sprout_after_arming = true;
        config.groundcover_field = false;
        let sc = &mut config.bloomcrown;
        sc.seed_attrition_per_s = 0.0;
        sc.establish_water_min = 0.0;
        sc.establish_light_min = 0.0;
        sc.establish_saturated_max = 1.0;
        sc.maintenance = 0.0;
        sc.senescence = 0.0;
        let birth = Site { x: 0, y: 2, z: 0 };
        let death = Site { x: 1, y: 2, z: 1 };
        let contest = Site { x: 2, y: 2, z: 0 };
        let setup = |mode| {
            let mut cfg = config.clone();
            cfg.column_index = mode;
            let mut flora = Flora::new(cfg);
            inject(&mut flora, birth, Species::Bloomcrown, 1);
            let mut dead = newborn_stand(&flora.config, death, Species::Bloomcrown);
            dead.wood = 0.0;
            dead.foliage = 0.0;
            dead.reserve = 0.0;
            let mut under = newborn_stand(&flora.config, death, Species::Bloomcrown);
            under.place = FaceLayer::Under;
            under.wood = 0.2;
            let mut top = newborn_stand(&flora.config, contest, Species::Bloomcrown);
            top.wood = 0.1;
            let mut taller = top.clone();
            taller.place = FaceLayer::Under;
            taller.wood = 0.3;
            flora.stands = vec![dead, under, top, taller].into();
            for stand in &mut flora.stands {
                stand.id = flora.ledger.births;
                flora.ledger.births += 1;
            }
            flora.stands.sort_by_key(|s| flora.config.stand_key(s));
            flora
        };
        let (mut off, mut settle) = (setup(ColumnIndex::Off), setup(ColumnIndex::Settle));
        let (mut off_world, mut settle_world) = (slab(4, 3, 0.6), slab(4, 3, 0.6));
        let mut deaths = 0;
        for tick in 1..=12 {
            off.step_clocked(&mut off_world, 1);
            settle.step_clocked(&mut settle_world, 1);
            deaths += off.death_log().len();
            // Stand equality covers sites, places, list order, IDs and every stock/size.
            assert_eq!(off.stands, settle.stands, "tick {tick}");
            assert_eq!(off.ledger, settle.ledger, "ledger at tick {tick}");
            assert_eq!(off.ground, settle.ground, "ground at tick {tick}");
        }
        assert!(deaths > 0, "the dead top plant must leave the list");
        assert_eq!(off.ledger.establishments, 1, "the injected seed must sprout");
        assert!(off.stands.iter().any(|s| s.site == birth));
        assert!(off.stands.iter().any(|s| s.site == death && s.place == FaceLayer::Plant));
        assert!(off.ledger.escapes[Species::Bloomcrown.index()] > 0,
            "the taller plant beneath its cover must overtake it");
    }

    /// Test 1. A lone seed on a site whose gates fail **waits**: it is refused at its
    /// check, still there hours later, and germinates at the first check after the gate
    /// opens — not before it, and not on the tick the soil was wetted.
    #[test]
    fn a_lone_seed_waits_hours_and_germinates_at_the_first_check_after_the_gate_opens() {
        let mut config = FloraConfig::default();
        // This test is about waiting, not about attrition — nor about package SM's arming
        // check (`sprout_arming_tests`), so a passing check sprouts.
        config.bloomcrown.seed_attrition_per_s = 0.0;
        config.sprout_after_arming = false;
        assert!(
            config.bloomcrown.seed_max_age_s >= 3.0 * 3600.0,
            "bloomcrown's bank must outlive the wait"
        );
        let mut world = slab(3, 1, 0.05); // under the wilting point: no available water, the gate is shut
        let mut flora = Flora::new(config);
        let site = Site { x: 1, y: 2, z: 0 };
        inject(&mut flora, site, Species::Bloomcrown, 1);

        let first = next_check(site, flora.tick);
        run_to(&mut flora, &mut world, first);
        assert_eq!(flora.view().ledger.establishments, 0, "the gate is shut");
        assert_eq!(whole_seeds(&flora, site, Species::Bloomcrown).round(), 1.0);

        // Two hours pass (the fixture moves the clock without running the model), and the
        // ground is wetted between checks.
        flora.tick += 2 * HOUR_TICKS;
        wet(&mut world, 1, 0, 0.6);
        let open = next_check(site, flora.tick);
        run_to(&mut flora, &mut world, open - 1);
        assert_eq!(
            flora.view().ledger.establishments,
            0,
            "a site is not tested between its checks"
        );
        flora.step(&mut world);
        assert_eq!(flora.tick, open);
        assert_eq!(
            flora.view().ledger.establishments,
            1,
            "it germinates at the check"
        );
        let born = flora.view().stand_at(site).expect("a stand");
        assert_eq!(born.species, Species::Bloomcrown);
        let sc = &flora.config.bloomcrown;
        assert_eq!(
            born.wood,
            newborn_stocks(sc, package_of(sc)).0,
            "one whole seed's seedling"
        );
        assert_eq!(whole_seeds(&flora, site, Species::Bloomcrown), 0.0);
        assert_eq!(
            flora.view().ledger.seeds_germinated[Species::Bloomcrown.index()],
            1
        );
        assert_conserved(&flora, "after the germination");
    }

    /// Test 2. Attrition kills **whole seeds** — a cohort always holds a whole number of
    /// packages — and every seed it kills is in the litter with its mineral.
    #[test]
    fn attrition_removes_whole_seeds_and_conserves_organic_into_litter() {
        let mut config = FloraConfig::default();
        // The test's own rates: about four tenths of the seeds die per 30 s check, and
        // litter does not decompose, so the litter is exactly what the seeds left.
        config.bloomcrown.seed_attrition_per_s = 1.0 / 60.0;
        config.decomposition = 0.0;
        let package = package_of(&config.bloomcrown);
        let mut world = slab(3, 1, 0.05); // shut, so nothing germinates
        let mut flora = Flora::new(config);
        let site = Site { x: 1, y: 2, z: 0 };
        inject(&mut flora, site, Species::Bloomcrown, 40);

        let mut before = 40.0;
        let mut died_total = 0.0;
        let mut some_died_some_lived = false;
        for _ in 0..3 {
            let litter0 = flora.view().ground_at(site).unwrap().litter;
            let lmin0 = flora.view().ground_at(site).unwrap().litter_mineral;
            let t = next_check(site, flora.tick);
            run_to(&mut flora, &mut world, t);
            let now = whole_seeds(&flora, site, Species::Bloomcrown);
            assert!(
                (now - now.round()).abs() < 1e-9,
                "a fraction of a seed: {now}"
            );
            let died = before - now.round();
            assert!(died >= 0.0);
            some_died_some_lived |= died > 0.0 && now.round() > 0.0;
            let g = flora.view().ground_at(site).unwrap();
            assert!(
                (g.litter - litter0 - died * package).abs() < 1e-12,
                "{died} dead seeds are {} of litter, not {}",
                died * package,
                g.litter - litter0
            );
            let n_tissue = flora.config.bloomcrown.n_tissue;
            assert!((g.litter_mineral - lmin0 - died * package * n_tissue).abs() < 1e-12);
            died_total += died;
            before = now.round();
            assert_conserved(&flora, "after a check");
        }
        assert!(some_died_some_lived, "the draws were all or nothing");
        assert_eq!(
            flora.view().ledger.seeds_died[Species::Bloomcrown.index()] as f64,
            died_total
        );
    }

    /// Test 3. The wind kernel: fat-tailed and isotropic. Most seeds within three hops,
    /// a few percent past ten, never the donor's own column, and capped at the world.
    #[test]
    fn the_wind_kernel_is_mostly_near_with_a_few_percent_past_ten_hops() {
        let hop = 2u32;
        let n = 20_000u64;
        let (mut near, mut far) = (0u64, 0u64);
        // Signs of the nonzero offsets, per axis: [negative, positive].
        let mut signs = [[0u64; 2]; 2];
        for i in 0..n {
            let mut rng = Rng::keyed(DOMAIN_WIND, 1, i, 0);
            let (dx, dz) = wind_offset(&mut rng, &FloraConfig::default(), hop, 1e9);
            assert!(
                (dx, dz) != (0, 0),
                "a wind seed never lands on its own column"
            );
            let d = ((dx * dx + dz * dz) as f64).sqrt();
            if d <= 3.0 * f64::from(hop) {
                near += 1;
            }
            if d > 10.0 * f64::from(hop) {
                far += 1;
            }
            for (axis, d) in [dx, dz].into_iter().enumerate() {
                if d != 0 {
                    signs[axis][usize::from(d > 0)] += 1;
                }
            }
        }
        let near = near as f64 / n as f64;
        let far = far as f64 / n as f64;
        assert!(near > 0.6, "only {near} within three hops");
        assert!((0.02..=0.1).contains(&far), "{far} past ten hops");
        for [neg, pos] in signs {
            let share = pos as f64 / (neg + pos) as f64;
            assert!((0.47..=0.53).contains(&share), "not isotropic: {signs:?}");
        }
        // Capped at the world.
        for i in 0..2_000u64 {
            let mut rng = Rng::keyed(DOMAIN_WIND, 2, i, 0);
            let (dx, dz) = wind_offset(&mut rng, &FloraConfig::default(), hop, 5.0);
            assert!(((dx * dx + dz * dz) as f64).sqrt() <= 6.0, "({dx}, {dz})");
        }
    }

    /// Test 4. Spores land only on sites whose ground passes the species' gate — every
    /// gate but light — and the rain that finds none falls as litter.
    #[test]
    fn spores_land_only_on_sites_that_pass_the_gate() {
        // A checkerboard of 4 × 4 damp blocks: a velvetpad's 3 × 3 root box reads damp
        // enough (0.3) inside a block and too dry across the corners and outside.
        let (width, depth) = (16u32, 16u32);
        let mut world = slab(width, depth, 0.05);
        for z in 0..depth {
            for x in 0..width as i64 {
                if (x as u32 / 4 + z / 4) % 2 == 0 {
                    wet(&mut world, x, z, 0.6);
                }
            }
        }
        let mut config = FloraConfig::default();
        config.velvetpad.dispersal = Dispersal::Spores;
        config.velvetpad.hop = 5;
        let sc = config.velvetpad.clone();
        let view = world.view();
        let home = Site { x: 8, y: 2, z: 8 };
        let ground: Vec<Ground> = Vec::new();
        let (mut banked, mut lost) = (0, 0);
        for tick in 0..400u64 {
            match landing(&view, &ground, &FloraConfig::default(), &sc, home, 0.0, 11, tick) {
                Landing::Bank(site) => {
                    banked += 1;
                    assert_ne!(site, home);
                    let g = establishment_gates(&view, site, &sc);
                    assert!(
                        g.pore_ok && g.aeration_ok && g.depth_ok && g.standing_ok,
                        "a spore landed on {site:?}, which fails {g:?}"
                    );
                }
                Landing::Lost(_) => lost += 1,
                Landing::Retry => {}
            }
        }
        assert!(banked > 100, "only {banked} landed");
        assert!(lost > 0, "a sparse habitat should lose some of the rain");
    }

    /// Test 5. Water landings fall only on standing-water margins: settled water on the
    /// face or beside it, and the face no deeper than the species can stand in.
    #[test]
    fn water_landings_fall_only_at_standing_water_margins() {
        let (width, depth) = (14u32, 7u32);
        let config_w = VoxelConfig {
            width,
            height: 8,
            depth,
            voxel_m: 1.0,
            seed: 5,
            rain_m_per_s: 0.0,
            ..VoxelConfig::default()
        };
        let mut world = World::empty(config_w);
        // A pool: its floor one voxel down, x 6..=8, z 2..=4, a metre of water on it.
        let pool = |x: i64, z: u32| (6..=8).contains(&x) && (2..=4).contains(&z);
        for z in 0..depth {
            for x in 0..width as i64 {
                soil(&mut world, x, 1, z, 0.9);
                if !pool(x, z) {
                    soil(&mut world, x, 2, z, 0.5);
                }
            }
        }
        for z in 2..=4u32 {
            for x in 6..=8i64 {
                world.apply(WorldCommand::AddWater {
                    x,
                    y: 2,
                    z,
                    volume_m3: 1.0,
                });
            }
        }
        let mut config = FloraConfig::default();
        config.siphonreed.dispersal = Dispersal::Water;
        config.siphonreed.hop = 6;
        let sc = config.siphonreed.clone();
        let view = world.view();
        let margin = |s: Site| {
            crate::step::standing_water_beside(&view, s) > 0.0
                && view.standing_depth_m(i64::from(s.x), s.y, s.z) <= sc.drown_depth_m
        };
        // Some margins exist, and the pool floor (a metre deep) is not one of them.
        assert!(margin(Site { x: 5, y: 2, z: 3 }));
        assert!(!margin(Site { x: 7, y: 1, z: 3 }));
        assert!(!margin(Site { x: 1, y: 2, z: 3 }));
        let home = Site { x: 2, y: 2, z: 3 };
        let ground: Vec<Ground> = Vec::new();
        let mut banked = 0;
        for tick in 0..200u64 {
            match landing(&view, &ground, &FloraConfig::default(), &sc, home, 0.0, 11, tick) {
                Landing::Bank(site) => {
                    banked += 1;
                    assert!(
                        margin(site),
                        "a water seed landed off the margin at {site:?}"
                    );
                }
                other => panic!("margins are in reach, yet {other:?}"),
            }
        }
        assert_eq!(banked, 200);
    }

    /// Test 6. A runner daughter: on a free neighbouring cell, paid for out of the
    /// parent's reserve, nothing banked, and conserved.
    #[test]
    fn a_runner_daughter_is_adjacent_paid_from_the_reserve_and_conserved() {
        let mut config = FloraConfig::default();
        // The test's own numbers: every package is a runner, and one tick funds one.
        config.springturf.clonal_share = 1.0;
        config.springturf.propagule_rate = 1.0;
        config.springturf.donor_reserve_floor = 0.0;
        let sc = config.springturf.clone();
        let package = package_of(&sc);
        let mut world = slab(5, 1, 0.6);
        let mut flora = Flora::new(config);
        assert!(flora.apply(
            &world,
            crate::Command::Seed {
                x: 2,
                z: 0,
                species: Species::Springturf,
                wood: sc.wood_max,
            }
        ));
        let parent = Site { x: 2, y: 2, z: 0 };
        flora.step(&mut world);

        let v = flora.view();
        assert_eq!(v.stands.len(), 2, "one daughter");
        let daughter = v
            .stands
            .iter()
            .find(|s| s.site != parent)
            .expect("a daughter");
        let dx = (i64::from(daughter.site.x) - 2).abs();
        assert_eq!(dx, 1, "adjacent: {:?}", daughter.site);
        assert_eq!(daughter.species, Species::Springturf);
        assert_eq!(daughter.wood, sc.alive_min);
        assert!((daughter.material() - package).abs() < 1e-15);
        let slot = Species::Springturf.index();
        assert_eq!(v.ledger.clonal_births[slot], 1);
        assert_eq!(v.ledger.establishments, 1);
        // Paid out of the reserve: what the parent funded is the package plus what it is
        // still saving.
        let mother = v.stand_at(parent).expect("the parent");
        assert!(
            (v.ledger.propagule_funded[slot] - package - mother.parcel).abs() < 1e-15,
            "funded {} for a {package} package and {} saved",
            v.ledger.propagule_funded[slot],
            mother.parcel
        );
        assert!(
            v.ground.iter().all(|g| g.seeds.is_empty()),
            "a runner banks nothing"
        );
        assert_conserved(&flora, "after the runner");
    }

    /// Test 7. A banked site is tested only at its own check — except on the tick a
    /// shower ends, when every bank is.
    #[test]
    fn a_site_is_not_tested_between_checks_except_on_a_shower_flush() {
        let mut config = FloraConfig::default();
        config.bloomcrown.seed_attrition_per_s = 0.0;
        // When a site is tested, not package SM's arming (`sprout_arming_tests`).
        config.sprout_after_arming = false;
        let mut world = slab(4, 1, 0.6); // open: a bloomcrown passes everywhere
        let mut flora = Flora::new(config);

        // Banked on the tick of its own check, so the whole period is between checks.
        let a = Site { x: 1, y: 2, z: 0 };
        let first = next_check(a, 0);
        run_to(&mut flora, &mut world, first);
        inject(&mut flora, a, Species::Bloomcrown, 1);
        run_to(&mut flora, &mut world, first + PERIOD - 1);
        assert_eq!(
            flora.view().ledger.establishments,
            0,
            "tested between checks"
        );
        flora.step(&mut world);
        assert_eq!(
            flora.view().ledger.establishments,
            1,
            "not tested at its check"
        );

        // A second bank, between its checks, and a shower that ends this tick.
        let b = Site { x: 3, y: 2, z: 0 };
        inject(&mut flora, b, Species::Bloomcrown, 1);
        let due = next_check(b, flora.tick);
        assert!(
            due > flora.tick + 1,
            "the fixture needs a tick that is not b's check"
        );
        flora.was_raining = true; // the world is dry: the shower has just ended
        flora.step(&mut world);
        assert!(flora.tick < due);
        assert_eq!(
            flora.view().ledger.establishments,
            2,
            "the flush did not test it"
        );
        assert!(flora.view().stand_at(b).is_some());
        assert_conserved(&flora, "after the flush");
    }

    /// The package a donor saves for is the material a germination needs to build a stand
    /// at exactly `alive_min` of wood, so `w_frac · package` must not land **under**
    /// `alive_min` in f64 — a newborn a hair under it would be born and die on its first
    /// tick. It is exact at every preset's placeholders, and this is the test a new preset
    /// has to keep passing. The **minimum** package, that is: bigger seeds are whole multiples of it (`a_bigger_seed_costs_its_mass_…`).
    #[test]
    fn one_package_builds_a_stand_at_exactly_alive_min() {
        let config = FloraConfig::default().minimum_seeds();
        for species in Species::ALL {
            let sc = config.species(species).clone();
            let package = package_of(&sc);
            let want = sc.alive_min / 0.4;
            assert!(
                (package - want).abs() < 1e-15,
                "{}: a {package} package for a {want} split",
                species.name()
            );
            let wood = sc.propagule_split[0] * package;
            assert!(
                wood >= sc.alive_min,
                "a package builds {wood} of wood, under {}",
                sc.alive_min
            );
            assert!(
                wood - sc.alive_min <= 1e-15,
                "a package builds {wood}, which is not alive_min {}",
                sc.alive_min
            );
        }
        // A species that cannot put anything into wood has no package at all, and
        // `propagate` and germination both skip it rather than dividing by zero.
        let mut odd = SpeciesConfig::bloomcrown();
        odd.propagule_split = [0.0, 0.5, 0.5];
        assert_eq!(package_of(&odd), 0.0);
    }

    /// The gap lottery: weighted by whole packages, reproducible per (world, site, tick),
    /// and **blind to the order the candidates arrive in** — which is R4.5's requirement,
    /// since that order is `Species::ALL` today and could be a storage order tomorrow.
    ///
    /// Two hundred seeded draws at weights 1 and 3: both species win somewhere, the counts
    /// sit near the weights, and swapping the two candidates round gives the identical
    /// winner on all two hundred.
    #[test]
    fn the_gap_lottery_follows_the_weights_and_not_the_order_it_is_handed() {
        let (b, u) = (Species::Bloomcrown, Species::Umbrellafrond);
        let mut wins = [0usize; 2];
        let mut swapped_disagreements = 0;
        for site in 0..200u64 {
            let one = lottery(11, site, 3, &[(b, 1), (u, 3)]).expect("two candidates");
            let other = lottery(11, site, 3, &[(u, 3), (b, 1)]).expect("two candidates");
            if one != other {
                swapped_disagreements += 1;
            }
            wins[one.index()] += 1;
        }
        assert_eq!(
            swapped_disagreements, 0,
            "the order the candidates came in moved the winner"
        );
        assert!(
            wins[0] > 0 && wins[1] > 0,
            "one species never won: {wins:?}"
        );
        // 1:3 over 200 draws is 50 against 150; anything inside 35..65 is the weights and
        // not the enum order, which would be 200 against 0.
        assert!(
            (35..=65).contains(&wins[0]),
            "weights 1 and 3 gave {wins:?}"
        );
        assert_eq!(wins[0] + wins[1], 200);

        // Degenerate cases: nothing to draw among, and one candidate that always wins
        // whatever its weight.
        assert_eq!(lottery(11, 0, 0, &[]), None);
        assert_eq!(lottery(11, 0, 0, &[(u, 1)]), Some(u));
        assert_eq!(
            lottery(11, 0, 0, &[(b, 0), (u, 0)]),
            None,
            "no packages, no winner"
        );
    }

    /// Spending a seed takes it from the **oldest** bin that holds one: a one-seed bin
    /// goes whole with its mineral, a larger one gives up  of itself and keeps its
    /// start, and another species' bins are not touched.
    #[test]
    fn spending_a_seed_takes_it_from_the_oldest_bin_that_holds_one() {
        let package = package_of(&SpeciesConfig::bloomcrown());
        let mut g = Ground::new(Site { x: 0, y: 1, z: 0 }, 0.0);
        for (start, n) in [(0u64, 1.0), (10, 2.0), (20, 3.0)] {
            g.seeds.push(SeedCohort {
                species: Species::Bloomcrown,
                organic: n * package,
                mineral: 0.02 * n * package,
                bin_start_tick: start,
            });
        }
        g.seeds.push(SeedCohort {
            species: Species::Umbrellafrond,
            organic: 1.0,
            mineral: 0.02,
            bin_start_tick: 0,
        });
        let (organic, mineral) = spend_seed(&mut g, Species::Bloomcrown, package).expect("a seed");
        assert_eq!((organic, mineral), (package, 0.02 * package));
        assert_eq!(g.seeds[0].bin_start_tick, 10, "the one-seed bin went whole");
        let (organic, _) = spend_seed(&mut g, Species::Bloomcrown, package).expect("a seed");
        assert!((organic - package).abs() < 1e-15);
        assert_eq!(
            g.seeds[0].bin_start_tick, 10,
            "a part-spent bin keeps its start"
        );
        assert!((g.seeds[0].organic - package).abs() < 1e-15);
        for _ in 0..4 {
            assert!(spend_seed(&mut g, Species::Bloomcrown, package).is_some());
        }
        assert_eq!(
            spend_seed(&mut g, Species::Bloomcrown, package),
            None,
            "six seeds, no more"
        );
        assert_eq!(g.seeds.len(), 1);
        assert_eq!((g.seeds[0].organic, g.seeds[0].mineral), (1.0, 0.02));
    }

    /// The same allocation against **every preset's own split**, on a hair under the
    /// minimum package (the rounding case), on the minimum package itself and on a
    /// bigger seed: the wood is `alive_min` on the nose for the first two and `w_frac` of
    /// the seed for the third, no stock is negative, the total is preserved,
    /// and the foliage and reserve are the intended fractions to within the rounding that
    /// is being corrected. The last two cases are the degenerate splits a future preset
    /// could bring — no reserve at all, and a bank that somehow holds less than
    /// `alive_min`.
    #[test]
    fn a_newborn_s_wood_is_exactly_alive_min_for_every_split() {
        let config = FloraConfig::default().minimum_seeds();
        for species in Species::ALL {
            let sc = config.species(species).clone();
            let [w_frac, p_frac, q_frac] = sc.propagule_split;
            assert!(
                (w_frac + p_frac + q_frac - 1.0).abs() < 1e-15,
                "the split sums to one"
            );
            assert!(sc.alive_min <= sc.wood_max, "alive_min over wood_max");
            let minimum = package_of(&sc);
            for organic in [minimum * (1.0 - 2e-16), minimum, 0.2] {
                let (wood, foliage, reserve) = newborn_stocks(&sc, organic);
                let want = if organic <= minimum * (1.0 + 1e-9) {
                    sc.alive_min
                } else {
                    w_frac * organic
                };
                assert_eq!(wood, want, "wood {wood} for {organic} of material");
                assert!(
                    foliage >= 0.0 && reserve >= 0.0,
                    "{wood} {foliage} {reserve}"
                );
                assert!(
                    ((wood + foliage + reserve) - organic).abs() <= 4e-18,
                    "{wood} + {foliage} + {reserve} against {organic} paid"
                );
                assert!(
                    (foliage - p_frac * organic).abs() <= 1e-17,
                    "foliage {foliage}"
                );
                if organic <= package_of(&sc) {
                    assert!(
                        (reserve - q_frac * organic).abs() <= 1e-17,
                        "reserve {reserve}"
                    );
                }
            }
        }
        // A split with nothing in the reserve: the remainder is zero and never negative.
        let mut dry = SpeciesConfig::bloomcrown();
        dry.propagule_split = [0.5, 0.5, 0.0];
        dry.seed_mass = 1;
        let (wood, foliage, reserve) = newborn_stocks(&dry, package_of(&dry));
        assert_eq!(wood, dry.alive_min);
        assert!(reserve >= 0.0 && reserve < 1e-17, "reserve {reserve}");
        assert!((wood + foliage + reserve - package_of(&dry)).abs() <= 4e-18);
        // And a bank under `alive_min`, which the candidate filter cannot produce: the wood
        // takes all of it and the stand is born dying rather than born rich.
        let tiny = 0.5 * dry.alive_min;
        let (wood, foliage, reserve) = newborn_stocks(&dry, tiny);
        assert_eq!((wood, foliage, reserve), (tiny, 0.0, 0.0));
    }

    /// The bank's size bound is by construction and not by a cap: a lifetime in bins of
    /// `ceil(lifetime / seed_cohorts_max)` holds at most `seed_cohorts_max + 1` of them,
    /// whatever the two numbers are and whether or not they divide.
    #[test]
    fn the_bin_width_bounds_a_bank_at_the_cohort_cap_plus_one() {
        for cap in 1..=12usize {
            for &life_s in &[0.05, 0.1, 1.0, 2.0, 7.0, 600.0] {
                let mut sc = SpeciesConfig::bloomcrown();
                sc.seed_max_age_s = life_s;
                sc.seed_cohorts_max = cap;
                let w = bin_ticks(&sc);
                assert!(w >= 1, "a zero-width bin at cap {cap}, life {life_s}");
                // Every bin start a landing can produce, over one lifetime of ticks: the
                // bins alive at once are the distinct starts inside the lifetime, plus the
                // one the oldest is expiring out of.
                let life_ticks = (life_s / DT) as u64;
                let live = life_ticks / w + 1;
                assert!(
                    live <= cap as u64 + 1,
                    "cap {cap}, life {life_s}: {live} live bins of {w} ticks"
                );
            }
        }
        // Bloomcrown's own: 8 h over 4 bins is 2 h, 144,000 ticks, exactly.
        let bloom = SpeciesConfig::bloomcrown();
        assert_eq!(bin_ticks(&bloom), 144_000);
        assert_eq!(bin_start(0, &bloom), 0);
        assert_eq!(bin_start(143_999, &bloom), 0);
        assert_eq!(bin_start(144_000, &bloom), 144_000);
    }

    // ------------------------------------------------ package SU: succession

    /// Plant a founder of `species` on column `x` of a one-row slab.
    fn founder(flora: &mut Flora, world: &World, x: i64, species: Species, wood: f64) {
        assert!(flora.apply(
            world,
            crate::Command::Seed {
                x,
                z: 0,
                species,
                wood
            }
        ));
    }

    /// SU 1, under CONTEST (2026-10-05). A woody seed banked under a **ground cover**
    /// comes up through it on a check whose draw says so — armed at that check, sprouting
    /// at the next — **beside** the cover: a recruit of its own on the face, the cover
    /// alive and nothing overtopped. Every unit accounted for. The arm **survives the
    /// cover** between the two checks: a site held by a ground cover is not a site that
    /// "gained a stand".
    #[test]
    fn a_woody_seed_comes_up_through_ground_cover_beside_the_cover() {
        let mut config = FloraConfig::default();
        // The test's own: a certain draw, so the checks are named; no attrition, and a
        // cover that sends nothing, so the site holds exactly what the test put there.
        // The canopy gate (now read under the cover's own shade) is not the subject.
        config.bloomcrown.overtop_per_check = 1.0;
        config.bloomcrown.establish_light_margin = 0.0;
        config.bloomcrown.seed_attrition_per_s = 0.0;
        config.springturf.propagule_rate = 0.0;
        assert!(
            config.springturf.ground_cover,
            "springturf is a ground cover"
        );
        assert!(config.sprout_after_arming, "the shipped bank arms first");
        let mut world = slab(4, 1, 0.6);
        let mut flora = Flora::new(config);
        let site = Site { x: 1, y: 2, z: 0 };
        founder(&mut flora, &world, 1, Species::Springturf, 0.05);
        inject(&mut flora, site, Species::Bloomcrown, 1);
        let arm = next_check(site, flora.tick);
        run_to(&mut flora, &mut world, arm);
        {
            let v = flora.view();
            assert_eq!(v.stand_at(site).unwrap().species, Species::Springturf);
            assert_eq!(
                v.ground_at(site).and_then(|g| g.sprouting),
                Some(Species::Bloomcrown),
                "armed under the cover"
            );
        }
        let sprout = next_check(site, arm);
        run_to(&mut flora, &mut world, sprout - 1);
        assert_eq!(
            flora.view().ground_at(site).and_then(|g| g.sprouting),
            Some(Species::Bloomcrown),
            "the arm survives the cover between checks"
        );
        flora.step(&mut world);
        let v = flora.view();
        let on: Vec<Species> = v.stands_on(site).iter().map(|s| s.species).collect();
        assert!(on.contains(&Species::Bloomcrown), "the woody seedling came up: {on:?}");
        assert!(on.contains(&Species::Springturf), "beside the cover: {on:?}");
        assert_eq!(v.ledger.overtopped[Species::Springturf.index()], 0);
        assert_eq!(v.ledger.deaths, 0, "nothing died");
        assert_eq!(v.ledger.recruits[Species::Bloomcrown.index()], 1);
        assert_eq!(v.ledger.seeds_germinated[Species::Bloomcrown.index()], 1);
        assert_eq!(v.ground_at(site).unwrap().sprouting, None, "the arm is spent");
        assert_conserved(&flora, "after the recruit");
    }

    /// SU × SM: an arm under a stand that is **not** a ground cover is cleared at the
    /// site's check — a site that gained such a stand holds it — while the same woody
    /// arm under a ground cover stays.
    #[test]
    fn a_stand_that_is_not_a_cover_clears_an_arm_and_a_cover_does_not() {
        let mut config = FloraConfig::default();
        config.bloomcrown.overtop_per_check = 1.0;
        config.bloomcrown.establish_light_margin = 0.0;
        config.bloomcrown.seed_attrition_per_s = 0.0;
        config.umbrellafrond.propagule_rate = 0.0;
        config.springturf.propagule_rate = 0.0;
        let mut world = slab(6, 1, 0.6);
        let mut flora = Flora::new(config);
        founder(&mut flora, &world, 1, Species::Springturf, 0.05);
        founder(&mut flora, &world, 4, Species::Umbrellafrond, 0.3);
        let (cover, frond) = (Site { x: 1, y: 2, z: 0 }, Site { x: 4, y: 2, z: 0 });
        for site in [cover, frond] {
            inject(&mut flora, site, Species::Bloomcrown, 1);
            let gi = flora
                .ground
                .binary_search_by_key(&site, |g| g.site)
                .unwrap();
            flora.ground[gi].sprouting = Some(Species::Bloomcrown);
        }
        let t = next_check(cover, flora.tick).max(next_check(frond, flora.tick));
        run_to(&mut flora, &mut world, t);
        let v = flora.view();
        assert_eq!(
            v.ground_at(frond).and_then(|g| g.sprouting),
            None,
            "cleared"
        );
        assert_eq!(v.stand_at(frond).unwrap().species, Species::Umbrellafrond);
        assert!(
            v.stands_on(cover).iter().any(|s| s.species == Species::Bloomcrown)
                || v.ground_at(cover).and_then(|g| g.sprouting) == Some(Species::Bloomcrown),
            "under the cover the arm stood, or it has sprouted beside it"
        );
    }

    /// SU 1, the other half: only a **woody** seed overtops, and only a **ground cover**
    /// is overtopped. A ground cover's seed waits under another cover, and a woody seed
    /// waits under a stand that is not a cover.
    #[test]
    fn only_woody_seeds_overtop_and_only_ground_covers_are_overtopped() {
        let mut config = FloraConfig::default();
        config.bloomcrown.overtop_per_check = 1.0;
        for sc in [&mut config.bloomcrown, &mut config.springturf] {
            sc.seed_attrition_per_s = 0.0;
        }
        config.velvetpad.propagule_rate = 0.0;
        config.umbrellafrond.propagule_rate = 0.0;
        // The subject is the woody rule: the grass's own (velvetpad-only) overtopping off.
        config.springturf.overtop_per_check = 0.0;
        assert!(
            !config.umbrellafrond.ground_cover,
            "a frond is not a ground cover"
        );
        let mut world = slab(6, 1, 0.6);
        let mut flora = Flora::new(config);
        founder(&mut flora, &world, 1, Species::Velvetpad, 0.15);
        founder(&mut flora, &world, 4, Species::Umbrellafrond, 0.3);
        let (pad, frond) = (Site { x: 1, y: 2, z: 0 }, Site { x: 4, y: 2, z: 0 });
        inject(&mut flora, pad, Species::Springturf, 3);
        inject(&mut flora, frond, Species::Bloomcrown, 3);
        let t = next_check(pad, flora.tick).max(next_check(frond, flora.tick));
        run_to(&mut flora, &mut world, t);
        let v = flora.view();
        assert_eq!(v.stand_at(pad).unwrap().species, Species::Velvetpad);
        assert_eq!(v.stand_at(frond).unwrap().species, Species::Umbrellafrond);
        assert_eq!(v.ledger.overtopped.iter().sum::<u64>(), 0);
        assert_eq!(v.ledger.establishments, 0);
    }

    /// SU 1: coming up through a mat is **harder** than taking a gap — a per-check draw
    /// below one, keyed like every other draw. The frequency is the chance.
    #[test]
    fn the_overtop_chance_is_a_keyed_per_check_draw() {
        let n = 20_000u64;
        let hits = (0..n).filter(|&t| overtops(3, 77, t, 0.02)).count() as f64 / n as f64;
        assert!((0.015..=0.025).contains(&hits), "{hits}");
        assert!((0..1000).all(|t| !overtops(3, 77, t, 0.0)));
        assert!((0..1000).all(|t| overtops(3, 77, t, 1.0)));
        assert_eq!(overtops(3, 77, 5, 0.5), overtops(3, 77, 5, 0.5));
        let config = FloraConfig::default();
        for species in [
            Species::Bloomcrown,
            Species::Vaulttree,
            Species::Lanternberry,
        ] {
            let p = config.species(species).overtop_per_check;
            assert!(p > 0.0 && p < 1.0, "{}: {p}", species.name());
        }
    }

    /// SU 2. Shrubs and trees carry **fewer, bigger seeds**: a seed is `seed_mass` minimum
    /// packages, the parent pays for all of it, and the seedling it starts is bigger —
    /// wood `w_frac` of the seed, not the bare `alive_min`. Ground covers keep one.
    #[test]
    fn a_bigger_seed_costs_its_mass_and_starts_a_bigger_seedling() {
        let config = FloraConfig::default();
        for species in [
            Species::Springturf,
            Species::Velvetpad,
            Species::Stonecushion,
        ] {
            assert_eq!(config.species(species).seed_mass, 1, "{}", species.name());
        }
        for species in [
            Species::Bloomcrown,
            Species::Vaulttree,
            Species::Lanternberry,
        ] {
            let sc = config.species(species);
            assert!(sc.seed_mass >= 2, "{}: {}", species.name(), sc.seed_mass);
            let minimum = sc.alive_min / sc.propagule_split[0];
            let seed = package_of(sc);
            assert!((seed - f64::from(sc.seed_mass) * minimum).abs() < 1e-15);
            let (wood, foliage, reserve) = newborn_stocks(sc, seed);
            assert!(wood > sc.alive_min, "{}: a bigger seedling", species.name());
            assert!((wood - sc.propagule_split[0] * seed).abs() < 1e-15);
            assert!(((wood + foliage + reserve) - seed).abs() < 1e-15);
        }
    }

    /// SU 2. The gap lottery weighs **seed count × seed mass**: one seed four times the
    /// minimum weighs what four minimum seeds do.
    #[test]
    fn the_gap_lottery_weighs_seed_count_by_seed_mass() {
        let mut big = SpeciesConfig::vaulttree();
        big.seed_mass = 4;
        let small = SpeciesConfig::springturf();
        assert_eq!(lottery_weight(1, &big), 4);
        assert_eq!(lottery_weight(4, &small), 4);
        assert_eq!(lottery_weight(3, &small), 3);
    }

    /// SU 3. The ground covers' shortcuts, reined in: a velvetpad's spore rain tries
    /// **two** faces, not eight — so on a patchy floor more of it falls where nothing
    /// grows — and a springturf sends 0.3 of its packages as runners, not 0.5.
    #[test]
    fn velvetpad_spores_try_twice_and_springturf_runs_less() {
        let config = FloraConfig::default();
        assert_eq!(config.velvetpad.spore_tries, 2);
        assert_eq!(config.umbrellafrond.spore_tries, 8);
        let (width, depth) = (16u32, 16u32);
        let mut world = slab(width, depth, 0.05);
        for z in 0..depth {
            for x in 0..width as i64 {
                if (x as u32 / 4 + z / 4) % 2 == 0 {
                    wet(&mut world, x, z, 0.6);
                }
            }
        }
        let view = world.view();
        let home = Site { x: 8, y: 2, z: 8 };
        let ground: Vec<Ground> = Vec::new();
        let banked = |tries: u32| {
            let mut sc = config.velvetpad.clone();
            sc.hop = 5;
            sc.spore_tries = tries;
            (0..400u64)
                .filter(|&t| matches!(landing(&view, &ground, &FloraConfig::default(), &sc, home, 0.0, 11, t), Landing::Bank(_)))
                .count()
        };
        let (two, eight) = (banked(2), banked(8));
        assert!(two < eight, "two tries banked {two}, eight {eight}");
        assert!(two > 0, "two tries still land some");
    }

    /// The spore picker as it stood before the dark bias: up to `spore_tries` columns
    /// drawn uniformly within `hop`, the first whose highest support face passes the
    /// ground gates. Kept here so `dark_spore_bias` 0 can be held to it.
    fn reference_spore_target(
        view: &VoxelView<'_>,
        ground: &[Ground],
        sc: &SpeciesConfig,
        home: Site,
        world_seed: u64,
        tick: u64,
    ) -> Landing {
        let home_index = view.config.index(home.x as i64, home.y, home.z) as u64;
        let c = view.config;
        let hop = sc.hop as i64;
        let span = (2 * hop + 1) as usize;
        let mut rng = Rng::keyed(DOMAIN_SPORES, world_seed, home_index, tick);
        let mut last = None;
        for _ in 0..sc.spore_tries.max(1) {
            let dx = rng.below(span) as i64 - hop;
            let dz = rng.below(span) as i64 - hop;
            let z = home.z as i64 + dz;
            if (dx, dz) == (0, 0) || z < 0 || z >= c.depth as i64 {
                continue;
            }
            let Some(site) = highest_support(view, home.x as i64 + dx, z as u32) else {
                continue;
            };
            if site == home {
                continue;
            }
            last = Some(site);
            if ground_passes(view, ground, site, sc) {
                return Landing::Bank(site);
            }
        }
        last.map_or(Landing::Retry, Landing::Lost)
    }

    /// A wet 16 × 16 slab with a rock roof at `y = 4` over `z >= 10`: the floor under it is
    /// dark, the roof's top and the open floor are lit. Litter on every floor face, so the
    /// lit floor passes the glowcap's substrate gate too.
    fn half_roofed() -> (World, Vec<Ground>) {
        let (width, depth) = (16u32, 16u32);
        let mut world = slab(width, depth, 0.6);
        for z in 10..depth {
            for x in 0..width as i64 {
                world.apply(WorldCommand::SetMaterial {
                    x,
                    y: 4,
                    z,
                    material: Material::Rock,
                });
            }
        }
        let mut ground = Vec::new();
        for z in 0..depth {
            for x in 0..width {
                let mut g = Ground::new(Site { x, y: 2, z }, 0.0);
                g.litter = 1.0;
                ground.push(g);
            }
        }
        ground.sort_by_key(|g| g.site);
        (world, ground)
    }

    /// `dark_spore_bias` 0 picks exactly what the undarkened picker picks; above 0 a larger
    /// share of the landings falls on dark faces.
    #[test]
    fn the_dark_spore_bias_at_zero_is_the_undarkened_pick_and_above_zero_favours_the_dark() {
        let (world, ground) = half_roofed();
        let view = world.view();
        let config = FloraConfig::default();
        let home = Site { x: 8, y: 2, z: 7 };
        let mut zero = config.glowcap.clone();
        zero.dark_spore_bias = 0.0;
        for tick in 0..600u64 {
            assert_eq!(
                landing(&view, &ground, &config, &zero, home, 0.0, 11, tick),
                reference_spore_target(&view, &ground, &zero, home, 11, tick),
                "tick {tick}"
            );
        }
        let dark_share = |sc: &SpeciesConfig| {
            let (mut dark, mut banked) = (0u32, 0u32);
            for tick in 0..2000u64 {
                if let Landing::Bank(site) = landing(&view, &ground, &config, sc, home, 0.0, 11, tick) {
                    banked += 1;
                    let sky = view.sky_visibility(site.x as i64, site.y, site.z);
                    if sc.darkness(sky) >= 0.5 {
                        dark += 1;
                    }
                }
            }
            assert!(banked > 500, "only {banked} landed");
            f64::from(dark) / f64::from(banked)
        };
        let mut strong = config.glowcap.clone();
        strong.dark_spore_bias = 4.0;
        let (at_zero, biased) = (dark_share(&zero), dark_share(&strong));
        assert!(
            biased > at_zero + 0.1,
            "bias {} lands {biased} on the dark, bias 0 {at_zero}",
            strong.dark_spore_bias
        );
    }
}

/// Retained allocation capacities; observation only.
impl cubarium_voxel::memory::HeapBytes for AttemptTrace {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        use cubarium_voxel::memory::child;
        self.sites.heap_bytes(r, &child(p, "sites"));
    }
}

cubarium_voxel::heap_struct!(Attempts {});


#[cfg(test)]
mod torus_tests {
    use super::*;
    use cubarium_voxel::{fixture, Command as WorldCommand, Material};

    // All five dispersal modes use the real propagation path and receipt/stock accounting.
    #[test]
    fn torus_seeds_cross_z_and_the_corner_with_closed_mass_ledgers() {
        for mode in [Dispersal::Drop, Dispersal::Wind, Dispersal::Wald, Dispersal::Spores, Dispersal::Water] {
            let mut world = fixture::flat(fixture::torus(8, 8, 8), 0);
            for z in 0..8 {
                for x in 0..8 {
                    world.apply(WorldCommand::SetMaterial { x, y: 1, z, material: Material::Soil });
                    fixture::pour(&mut world, x, z, 0.2);
                }
            }
            let mut config = FloraConfig::for_voxel_size(world.config().voxel_m);
            let sc = config.species_mut(Species::Bloomcrown);
            sc.dispersal = mode;
            sc.hop = 1;
            sc.propagule_rate = 0.0;
            sc.clonal_share = 0.0;
            sc.establish_water_min = 0.0;
            sc.establish_saturated_max = 1.0;
            sc.drown_depth_m = 1.0;
            sc.water_depth_min_m = 0.0;
            sc.spore_tries = 8;
            let home = Site { x: 0, y: 1, z: 0 };
            let mut flora = Flora::new(config);
            let wood = flora.config.bloomcrown.wood_max;
            assert!(flora.apply(&world, crate::Command::SeedOnFace { site: home, species: Species::Bloomcrown, wood }));
            let package = package_of(&flora.config.bloomcrown);
            let stock = 128.0 * package;
            flora.stands[0].parcel += stock;
            flora.ledger.seeded_organic_in += stock;
            flora.ledger.seeded_energy_in += stock * flora.config.bloomcrown.energy_density;
            for tick in 0..128 {
                flora.tick = tick;
                propagate(&mut flora, &world, 1.0, 1, &crate::spread::Active::all());
                let v = flora.view();
                assert!((v.organic() - v.ledger.expected_organic()).abs() < 1e-9, "{mode:?} tick {tick}: organic");
                assert!((v.mineral() - v.ledger.expected_mineral()).abs() < 1e-9, "{mode:?} tick {tick}: mineral");
                assert!((v.energy() - v.ledger.expected_energy()).abs() < 1e-8, "{mode:?} tick {tick}: energy");
            }
            assert!(flora.deliveries.iter().any(|d| d.recipient.z == 7), "{mode:?}: no seed crossed z");
            assert!(flora.deliveries.iter().any(|d| d.recipient.x == 7 && d.recipient.z == 7), "{mode:?}: no seed crossed the corner");
        }
    }
}
