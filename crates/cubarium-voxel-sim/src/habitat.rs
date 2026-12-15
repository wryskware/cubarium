//! The seeded example habitat for `cubarium voxel`.
//!
//! A fresh `cubarium voxel` run starts with an empty ecology: a stand appears only from
//! an `f` stdin line and an animal only from a `g` line. That is the right contract for a
//! harness and the wrong one for `--sink gpu`, whose whole job is to put a living world on
//! a screen without anyone typing at it. This module is the smallest thing that closes the
//! gap: one deterministic founder habitat built entirely out of the flora and fauna
//! crates' own commands, with no model rule changed and no new mechanic.
//!
//! Since the live-founders package it places the configured **sensed founder lineages**,
//! including `Founder::Blind` (littershredder) and `Founder::Browser` (frondgrazer founder),
//! through each lineage's founding path, with [`founder_arrival`] stores for bodies and
//! their own observation-only heuristics installed. The legacy `Species::Frondgrazer` animal is
//! still in the fauna crate and still reachable from the `g` stdin line; this seeder
//! stopped placing it. Those heuristics are also the ambient run's default; only an
//! explicitly supplied policy replaces a lineage's controllers.
//!
//! **It is a stage-1 dev scene, not a tuned ecology.** The species are placed by simple
//! environment proxies — standing water, rock or soil, height band — in clustered,
//! mixed-size patches. This follows the Stage 1 treatment and habitat grouping in
//! `design/art-direction/Cubarium_Art_Direction_v0.1.md`; the counts are chosen for a
//! populated picture. Nothing here is a balance claim, nothing here persists, and the
//! world it makes is the ordinary disposable development world. `--empty` asks for the
//! bare world back.

use std::sync::Arc;

use std::collections::BTreeMap;
use bevy_tasks::{ComputeTaskPool, TaskPool};
use rustc_hash::{FxHashMap, FxHashSet};

use cubarium_voxel::{Material, Settle, VoxelView, World, WaterPreroll};
use cubarium_voxel_fauna::{
    Command as FaunaCommand, Controller, Fauna, Founder, FounderPhysiology, ComponentId, RouteGraph,
    RouteMap, StartingStores, has_headroom,
};
use cubarium_voxel_flora::{
    Command as FloraCommand, Deposit, DepositKind, Flora, FloraConfig, FloraView, Site, Species, SpeciesConfig,
    adult_light_cover, establishment_gates_with_sky,
};

/// Hard cap on the startup settle, in ticks. `World::settle` stops as soon as the pooled
/// volume and the wet-cell count have both stopped moving; this is the bound on how long
/// it may look (`design/terrain-generation-plan-2026-09-21.md` §4.4).
const SETTLE_CAP: u32 = 600;

/// Ticks the stream is watched for after the settle, before anything is planted. Ten
/// simulated seconds: long enough for a spill front to finish arriving anywhere in the
/// chain, short enough to cost nothing anybody waits for.
const STREAM_WATCH_TICKS: u32 = 200;

/// The five producers in **placement order**. How many founders each gets per **square
/// metre of habitat it can actually live in**, the size of one colony and the cap a world
/// puts on it are the species' own `founder_per_m2`, `founder_colony` and `founder_cap`
/// ([`SpeciesConfig`]); a founder's starting wood, the dead wood under a glowcap, the
/// patch spacing and the canopy-shade proxy are `FloraConfig::founder_*`. All are knobs
/// in the plant registry (`flora.*`); this is only the order, which is structure.
///
/// The rates are the stage-1 scene's own counts read off the ring they were chosen on --
/// 128 x 24 at 0.25 m is 192 m² -- so a `default` ring looks as it did while a wider one
/// gets more geography's worth of plants rather than the same number spread thinner
/// (plan §5: "count founders by usable physical area and intended starting coverage,
/// with small-world caps, rather than fixed totals").
///
/// Package N's three are placed wherever their own gates pass, on the same terms: the
/// vaulttree **first**, as a few single canopy anchors, so the crowns it places shade the
/// sites the rest are then chosen on; the siphonreed in clumps on the banks its
/// standing-water gate finds (a dense rate over a narrow habitat: a reed bed), the
/// lanternberry in small groups. Their rates and caps are placeholders
/// (`design/backlog.md` §1).
const PRODUCERS: [Species; 8] = [
    Species::Vaulttree,
    Species::Bloomcrown,
    Species::Umbrellafrond,
    Species::Siphonreed,
    Species::Springturf,
    Species::Velvetpad,
    Species::Stonecushion,
    Species::Lanternberry,
];

/// The height a body steps between neighbouring support faces, metres — the same bound
/// `cubarium_voxel::walk::around_the_ring` asks the generator to keep, so a colony grows
/// over ground something could actually walk across.
const STEP_M: f64 = 0.5;

/// What the startup pre-roll did before anything was seeded.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PreRollReport {
    /// Whether the world opened with a shower (a scheduled closed cycle whose store
    /// could pay for one).
    pub opening_shower: bool,
    /// Ticks the opening shower fell for.
    pub shower_ticks: u32,
    /// The drain after it: the same convergence as the startup settle.
    pub drain: Settle,
    /// Ticks stepped after the drain until the lake stopped moving ([`LAKE_REST_WINDOW`]).
    pub lake_rest_ticks: u32,
    /// Every tick the pre-roll stepped: settle, shower, drain, the lake's rest and the
    /// stream watch.
    pub ticks: u32,
    /// **The direct founding** (`[world.founding] water_preroll = "direct"`,
    /// FOUNDING-FAST-B): the opening shower's rain poured into the sky-fed perched basins,
    /// cubic metres (zero for a simulated pre-roll), the faces its flood map counts as wet
    /// and those on the stream's traced course.
    pub poured_m3: f64,
    pub flood_faces: usize,
    pub stream_faces: usize,
}

/// The pre-roll's result: what it did, and the deepest standing water each support face
/// saw over the **whole** of it, shower included.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PreRoll {
    /// The startup settle, before the shower.
    pub settle: Settle,
    pub report: PreRollReport,
    /// Every support face, in [`support_sites`] order.
    pub sites: Vec<Site>,
    /// The deepest water each of `sites` stood under at any tick after the settle.
    pub wettest: Vec<f64>,
}

impl PreRoll {
    /// **The pre-roll of standing water, read only** (map editor plan §2): every support
    /// face and the water it stands under now, for a world whose water has moved since it
    /// was prepared. Nothing is stepped or poured: [`cubarium_voxel::poured::pour`] is not
    /// read-only even without rain, since it primes a spring. No settle and no shower are
    /// reported.
    pub fn from_standing(world: &World) -> PreRoll {
        let sites = support_sites(world);
        let view = world.view();
        let wettest = sites
            .iter()
            .map(|s| view.water_depth_m(i64::from(s.x), s.y, s.z))
            .collect();
        PreRoll {
            settle: Settle::default(),
            report: PreRollReport::default(),
            sites,
            wettest,
        }
    }
}

/// One walkable component's food for one lineage, at seeding.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ComponentFood {
    /// Edible organic matter a mouth reaches from faces in this component.
    pub stock: f64,
    /// Stands that stock comes from (browser: vascular stands; shredder: glowcaps;
    /// ripple-snail: the film sites, each a patch of its own).
    pub stands: usize,
    /// Living producers of the renewable part rooted in the component (shredder:
    /// litter-shedding stands and glowcaps; browser: the reached stands themselves;
    /// ripple-snail: the film sites, the film being alive).
    pub producers: usize,
    /// **Reported, not gated.** Browser: the reached stands' foliage regrowth ceiling
    /// `r_p · W`; shredder: the rooted producers' litterfall `m_p · P`; per hour.
    pub production_per_h: f64,
}

/// One component a lineage's founders were placed in, judged.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ComponentVerdict {
    pub component: usize,
    pub founders: usize,
    pub food: ComponentFood,
    pub habitable: bool,
}

/// One lineage's acceptance.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LineageVerdict {
    pub wanted: usize,
    pub placed: usize,
    /// Adult basal upkeep per founder per hour, as the founding gate judges it
    /// ([`founding_upkeep_per_hour`]: a x1 body's).
    pub upkeep_per_h: f64,
    /// The acceptance bar this verdict was judged against: founder-hours of upkeep a
    /// component's stock must cover per founder
    /// ([`cubarium_voxel_fauna::FoundingConfig::accept_founder_hours`]).
    pub accept_hours: f64,
    /// Every component holding at least one of this lineage's founders.
    pub components: Vec<ComponentVerdict>,
    /// Founders standing on no face of the lineage's route map at all.
    pub stranded: usize,
    /// Whether a habitable component also needs a living producer rooted in it (a
    /// [`cubarium_voxel_fauna::FoundingSite::LitterBed`] lineage's rule).
    pub needs_producer: bool,
    pub accepted: bool,
    /// The worst founder-occupied component's `stock / (founders · upkeep_per_h)`,
    /// scaled by `placed / wanted`; zero when nothing was placed and something was wanted.
    pub ratio: f64,
}

/// The world's acceptance (decisions §8): every lineage placed its full count, each in a
/// habitable component.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Acceptance {
    pub lineages: [LineageVerdict; Founder::COUNT],
    pub accepted: bool,
}

/// Fill around can keep an author's foodless founders while judging every automatic
/// founder normally. The original, whole-world acceptance remains in [`Seeded`].
#[derive(Clone, Debug, PartialEq)]
pub struct FillVerdict {
    pub acceptance: Acceptance,
    pub expectations: Vec<crate::found::checks::CheckRow>,
}

pub(crate) fn fill_verdict(
    world: &World, flora: &Flora, fauna: &Fauna, acceptance: &Acceptance,
    fixed_ids: &BTreeMap<u64, crate::found::intent::RuntimeId>,
) -> FillVerdict {
    use crate::found::{checks::{CheckRow, Group, Subject, Tier, display}, intent::RuntimeId};
    let fixed: BTreeMap<u64, u64> = fixed_ids.iter().filter_map(|(&editor, runtime)| {
        match runtime { RuntimeId::Animal(body) => Some((*body, editor)), _ => None }
    }).collect();
    let (view, fv, av) = (world.view(), flora.view(), fauna.view());
    let mut verdict = acceptance.clone();
    let mut expectations = Vec::new();
    for founder in Founder::ALL {
        let l = &mut verdict.lineages[founder.index()];
        if l.accepted { continue; }
        let phys = fauna.config().founder(founder);
        // Match acceptance's product range for flyers/gliders; walkers use the same
        // route map. Ownership is per (lineage, component), never per lineage alone.
        let product = if phys.founding_site == cubarium_voxel_fauna::FoundingSite::NearNectar {
            Some((nectar_sources(&view, &fv), founder.manifest().cone_range_m))
        } else {
            phys.glider.map(|g| (fruit_sources(&view, &fv), g.roost_search_m))
        };
        let map = product.is_none().then(|| judged_route_map(&view, phys, fauna.config().founding.clearance_margin_m));
        let mut automatic = std::collections::BTreeSet::new();
        let mut authored: BTreeMap<Option<usize>, Vec<_>> = BTreeMap::new();
        for a in av.animals.iter().filter(|a| a.founder == Some(founder)) {
            let component = match &product {
                Some((sources, reach)) => near_nectar(&view, sources, a.site, *reach).then_some(0),
                None => map.as_ref().unwrap().component_of(a.site),
            };
            if let Some(&id) = fixed.get(&a.id) {
                authored.entry(component).or_default().push((id, a.site));
            } else {
                automatic.insert(component);
            }
        }
        let mut report = |component, message: String| {
            // A mixed component retains its full demand, including its fixed bodies.
            if automatic.contains(&component) { return false; }
            let Some(entries) = authored.get(&component) else { return false; };
            for &(id, site) in entries {
                expectations.push(CheckRow {
                    tier: Tier::Quick,
                    check: "fill_acceptance".into(),
                    group: Group::Expectations,
                    message: format!("the acceptance check would refuse the {}: {message}", display(founder)),
                    at: Some([site.x as f64, site.y as f64, site.z as f64]),
                    subject: Some(Subject { editor_id: Some(id), lineage: Some(founder.name().into()), ..Subject::default() }),
                });
            }
            true
        };
        for c in l.components.iter_mut().filter(|c| !c.habitable) {
            if report(Some(c.component), format!(
                "component {} holds {:.3} food for {} founder(s) needing {:.3}{}",
                c.component, c.food.stock, c.founders,
                l.accept_hours * l.upkeep_per_h * c.founders as f64,
                if l.needs_producer && c.food.producers == 0 { " and has no living producer" } else { "" },
            )) { c.habitable = true; }
        }
        if l.stranded > 0 && report(None, format!("{} off the route map", l.stranded)) {
            l.stranded = 0;
        }
        // Missing requested founders are the fill's responsibility, even if a fixed
        // body elsewhere in this lineage also has an expectation.
        l.accepted = l.placed >= l.wanted && l.stranded == 0 && l.components.iter().all(|c| c.habitable);
    }
    verdict.accepted = verdict.lineages.iter().all(|l| l.accepted);
    FillVerdict { acceptance: verdict, expectations }
}

impl Acceptance {
    /// The lowest lineage ratio: what "best of a bad lot" ranks on.
    pub fn worse_ratio(&self) -> f64 {
        self.lineages
            .iter()
            .map(|l| l.ratio)
            .fold(f64::INFINITY, f64::min)
    }

    /// Why a world was refused, one clause per failing lineage; empty when accepted.
    pub fn reasons(&self) -> String {
        let mut out: Vec<String> = Vec::new();
        for founder in Founder::ALL {
            let l = &self.lineages[founder.index()];
            if l.accepted {
                continue;
            }
            let mut why: Vec<String> = Vec::new();
            if l.placed < l.wanted {
                why.push(format!("placed {} of {}", l.placed, l.wanted));
            }
            if l.stranded > 0 {
                why.push(format!("{} off the route map", l.stranded));
            }
            for c in l.components.iter().filter(|c| !c.habitable) {
                why.push(format!(
                    "component {} holds {:.3} for {} founder(s) needing {:.3}{}",
                    c.component,
                    c.food.stock,
                    c.founders,
                    l.accept_hours * l.upkeep_per_h * c.founders as f64,
                    if l.needs_producer && c.food.producers == 0 {
                        " and has no living producer"
                    } else {
                        ""
                    },
                ));
            }
            out.push(format!("{}: {}", founder.name(), why.join("; ")));
        }
        out.join(" | ")
    }
}

/// What [`seed`] put into the world.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seeded {
    pub stands: usize,
    pub logs: usize,
    /// Founder bodies placed, by [`Founder::index`]: littershredders, then frondgrazer
    /// founders.
    pub founders: [usize; Founder::COUNT],
    /// Bodies asked for and **not placed**, by [`Founder::index`]: the habitat held no
    /// site this lineage could live on. Reported, not papered over with a foodless
    /// fallback (plan §5).
    pub shortfall: [usize; Founder::COUNT],
    /// Litter tiles laid for the littershredders.
    pub litter_tiles: usize,
    /// What the startup settle measured before anything was planted.
    pub settle: Settle,
    /// What the rest of the pre-roll did.
    pub pre_roll: PreRollReport,
    /// The acceptance check on the seeded world.
    pub acceptance: Acceptance,
    /// Optional editor Fill verdict; ordinary founding still uses `acceptance`.
    pub fill_verdict: Option<FillVerdict>,
    /// Latticevine founders rooted.
    pub vines: usize,
    /// Faces the founding seeded with glassfilm (roster R2b,
    /// `FloraConfig::seed_film_at_founding`); 0 when the knob is off.
    pub film_sites: usize,
    /// Founder logs laid on the darkest faces (`SpeciesConfig::dark_founder_share` of the
    /// glowcap's founder count); also counted in `logs`.
    pub dark_logs: usize,
    /// Glowcap mycelium networks founded by rule 9 ([`Flora::found_mycelium`], MYC-SWITCH):
    /// the glowcap founds no stand.
    pub networks: usize,
    /// Founder stands planted, by [`Species::index`].
    pub stands_by_species: [usize; Species::COUNT],
    /// Lanternjaw eggs the founding bank buried ([`bury_founding_clutches`]).
    pub founding_eggs: usize,
    /// Why the founding bank buried nothing, when it was asked for and could not: a world
    /// with no prey component founds no clutches and says so (§2.9).
    pub founding_bank_refused: Option<String>,
    /// Faces each species was eligible for after the pre-roll (its establishment gates,
    /// adult upkeep and the water it would have stood in), by [`Species::index`]. A zero
    /// is an unmet niche.
    pub eligible_by_species: [usize; Species::COUNT],
    /// Of those, the faces still free when the species' turn came (the producers placed
    /// before it took the rest), by [`Species::index`]: what its founder count is drawn
    /// from. Zero for the decomposers, which are founded on their own terms.
    pub pool_by_species: [usize; Species::COUNT],
    /// The founders each producer asked for on its turn (its free faces times its
    /// `founder_per_m2`, under its cap, less any stands a save already carried), by
    /// [`Species::index`]: what [`Seeded::stands_by_species`] is measured against. Zero
    /// for the decomposers.
    pub asked_by_species: [usize; Species::COUNT],
    /// Everything the seeder brought in from outside, organic units: founder stands,
    /// logs, starter litter and founder bodies.
    pub imported_organic: f64,
    /// The world's dry support area at seeding, square metres ([`land_m2`]).
    pub land_m2: f64,
    /// What the founding table was scaled by: the dry support area over
    /// `FoundingConfig::reference_land_m2`, or 1 when that is zero.
    pub land_scale: f64,
    /// The founder counts the seeder asked for after scaling, by [`Founder::index`].
    pub wanted: [usize; Founder::COUNT],
    /// **Arrival by capacity**: the groups left pending on the roster
    /// ([`crate::arrival`]), in `founding_count`'s units, by [`Founder::index`]; all zero
    /// in the at-founding mode.
    pub pending: [usize; Founder::COUNT],
}

/// Standing water deeper than this share of a voxel makes a support face water, not
/// land, for [`land_m2`]. A classification threshold, not a model number.
const LAND_WATER_MAX_VOXELS: f64 = 0.5;

/// **The dry support area**, square metres: the support faces with no more than half a
/// voxel of standing water on them now. What a founding table's densities are per.
pub fn land_m2(world: &World, sites: &[Site]) -> f64 {
    let view = world.view();
    let wet = LAND_WATER_MAX_VOXELS * world.config().voxel_m;
    let dry = sites
        .iter()
        .filter(|s| view.water_depth_m(i64::from(s.x), s.y, s.z) <= wet)
        .count();
    dry as f64 * world.config().cell_area()
}

/// The factor a founding table is scaled by on a world of `land_m2`: `land_m2 /
/// reference_land_m2`, or 1 when the reference is not positive (counts as written).
pub fn land_scale(founding: &cubarium_voxel_fauna::FoundingConfig, land_m2: f64) -> f64 {
    if founding.reference_land_m2 > 0.0 { land_m2 / founding.reference_land_m2 } else { 1.0 }
}

/// A count scaled by `scale`, rounded; a count asked for at all keeps at least one, and
/// zero (a lineage the map leaves out) stays zero.
pub fn scaled_count(count: usize, scale: f64) -> usize {
    if count == 0 {
        return 0;
    }
    ((count as f64 * scale).round() as usize).max(1)
}

/// The founding table's counts at a world's `scale`: each lineage's count scaled
/// ([`scaled_count`]), except a lineage founded per world
/// ([`FounderPhysiology::founding_per_world`]), which keeps its count as written.
pub fn scaled_founder_counts(
    cfg: &cubarium_voxel_fauna::FaunaConfig,
    counts: [usize; Founder::COUNT],
    scale: f64,
) -> [usize; Founder::COUNT] {
    Founder::ALL.map(|f| {
        let n = counts[f.index()];
        if cfg.founder(f).founding_per_world { n } else { scaled_count(n, scale) }
    })
}

impl Seeded {
    /// The Fill verdict, or the original verdict when no entries were fixed.
    pub fn fill_acceptance(&self) -> &Acceptance {
        self.fill_verdict.as_ref().map_or(&self.acceptance, |v| &v.acceptance)
    }

    /// Every animal the seeder introduced.
    pub fn animals(&self) -> usize {
        self.founders.iter().sum()
    }
}

/// Seed the example habitat on a **fresh** world: its [`pre_roll`] first — settle, the
/// opening shower and its drain, the stream watched — and then every unit enters through
/// the ordinary founder, deposit and introduction inflows the layers already name.
/// Deterministic for a given world.
pub fn seed(world: &mut World, flora: &mut Flora, fauna: &mut Fauna) -> Seeded {
    let counts = fauna.config().founder_counts();
    seed_with_founder_counts(world, flora, fauna, counts)
}

/// Seed the example habitat with a caller-selected number of bodies per sensed lineage.
/// The normal ambient scene uses [`seed`]; this variant exists for bounded diagnosis arms
/// that need to change only the starting population while keeping the seeder's placement,
/// stores and controller setup identical.
pub fn seed_with_founder_counts(
    world: &mut World,
    flora: &mut Flora,
    fauna: &mut Fauna,
    founder_counts: [usize; Founder::COUNT],
) -> Seeded {
    seed_with_founder_counts_capturing(world, flora, fauna, founder_counts, None)
}

/// [`seed_with_founder_counts`], handing `mid_shower` a copy of the world half way
/// through the pre-roll's opening shower ([`pre_roll_capturing`]). What is seeded, and
/// on which world, is exactly what [`seed_with_founder_counts`] does.
pub fn seed_with_founder_counts_capturing(
    world: &mut World,
    flora: &mut Flora,
    fauna: &mut Fauna,
    founder_counts: [usize; Founder::COUNT],
    mid_shower: Option<&mut Option<World>>,
) -> Seeded {
    let clock = FoundingClock::new(&());
    let pre =
        pre_roll_watched(world, true, mid_shower, &clock).expect("an unwatched pre-roll completes");
    let seeded = seed_pre_rolled_watched(world, flora, fauna, &pre, founder_counts, &clock);
    clock.report(world.config().seed, 1);
    seeded
}

/// Hard cap on the opening rain, in ticks: five simulated minutes. The opening shower
/// falls at least the climate's `opening_min_s` (a minute) and then stops by the weather's
/// own rules, so this only ends rain that would not.
const SHOWER_CAP: u32 = 6000;

/// Hard cap on the drain after the opening shower, in ticks: two simulated minutes. The
/// drain stops as soon as `World::settle`'s convergence says the water has stopped
/// moving; this is only the bound on how long it may look. Measured at seed 1 with no
/// cap: `small` converges in 100 ticks, `wide` in 1,235, `default` in 1,889 — a
/// one-minute cap stopped both larger rings still moving.
const DRAIN_CAP: u32 = 2400;

/// The lake's rest after the drain (WX1d): one simulated minute, the window its volume
/// is compared over. `World::settle` asks for under one per cent per five seconds, and a
/// lake fed by slow seepage passes that while it is still rising by a third a minute:
/// the desk terrarium at seed 2 ended its drain at 17.8 m³ and stood at 42.8 m³ eight
/// minutes later, its perched pools draining through the aquifer and up its floor.
const LAKE_REST_WINDOW: u32 = 1200;

/// The lake is at rest when its volume moved by under this share of itself across a
/// [`LAKE_REST_WINDOW`].
const LAKE_REST_TOLERANCE: f64 = 0.01;

/// Hard cap on the lake's rest, in ticks: ten simulated minutes. Seed 2 of the desk
/// terrarium needs seven; before WX1b every terrarium spent five of them in its capped
/// opening shower, which is what hid this.
const LAKE_REST_CAP: u32 = 12_000;

/// Step until the lake's volume moves by under [`LAKE_REST_TOLERANCE`] across a
/// [`LAKE_REST_WINDOW`], or until [`LAKE_REST_CAP`]; the ticks stepped. A world with no
/// lake is at rest after one window. `watch` returning `false` stops it at once (a
/// cancelled founding, whose world is thrown away).
fn rest_the_lake(world: &mut World, mut watch: impl FnMut(&World, u32) -> bool) -> u32 {
    let _profile = cubarium_voxel::profile::founding::span("lake_rest");
    #[cfg(feature = "profile")]
    let water_before = cubarium_voxel::profile::founding::enabled().then(||
        cubarium_voxel::profile::Phase::ALL.map(cubarium_voxel::profile::nanos));
    let mut before = {
        let _sample = cubarium_voxel::profile::founding::span("lake_read");
        cubarium_voxel::hydrate::lake(world).volume_m3
    };
    let mut ticks = 0;
    while ticks < LAKE_REST_CAP {
        for k in 0..LAKE_REST_WINDOW {
            {
                let _step = cubarium_voxel::profile::founding::span("world_step");
                world.step();
            }
            if !watch(world, ticks + k + 1) {
                return ticks + k + 1;
            }
        }
        ticks += LAKE_REST_WINDOW;
        let now = {
            let _sample = cubarium_voxel::profile::founding::span("lake_read");
            cubarium_voxel::hydrate::lake(world).volume_m3
        };
        if (now - before).abs() <= LAKE_REST_TOLERANCE * now.max(before) {
            break;
        }
        before = now;
    }
    #[cfg(feature = "profile")]
    if let Some(before) = water_before {
        for (phase, before) in cubarium_voxel::profile::Phase::ALL.into_iter().zip(before) {
            let nanos = cubarium_voxel::profile::nanos(phase).saturating_sub(before);
            if nanos > 0 {
                eprintln!("founding_water_profile {{\"phase\":\"{phase:?}\",\"nanos\":{nanos},\"ticks\":{ticks},\"nested\":{}}}", phase.is_total());
            }
        }
    }
    ticks
}

/// The startup pre-roll, before anything is seeded.
///
/// 1. **Settle** as the startup always has ([`SETTLE_CAP`]).
/// 2. For a fresh closed world, **open with a shower**
///    (`cubarium_voxel::World::open_with_rain`): a shower starts now, gap or no gap, and
///    rains until the weather ends it (a forced downpour it turns into included), and the
///    water **drains** to rest again under the settle's own convergence, capped at
///    [`DRAIN_CAP`], and then the **lake** comes to rest ([`LAKE_REST_WINDOW`]). A closed
///    world's outlet is opened first, as the live run opens it before its first tick:
///    the shower the founders are judged against is the shower the running world has.
/// 3. **Watch the stream** for [`STREAM_WATCH_TICKS`], as before.
///
/// From the end of the settle on, every support face remembers the deepest water it
/// stood under, so a species is offered only a face it could have stood through that
/// shower on. The settle itself is not watched: out of the generator a lake is a flat
/// sheet laid to its datum that finds its own hollows in the first ticks, which is the
/// world arriving, not weather.
///
/// `open_with_a_shower` is `false` for a **resumed** world, which has had its weather.
pub fn pre_roll(world: &mut World, open_with_a_shower: bool) -> PreRoll {
    pre_roll_capturing(world, open_with_a_shower, None)
}

/// [`pre_roll`], and when `mid_shower` is given, a copy of the world **half way through
/// the opening shower** put into it: the tick half its guaranteed minimum
/// (`opening_min_s`) into it. Left `None` when the world did not rain.
/// The copy is taken, never stepped: the pre-roll itself runs exactly as [`pre_roll`].
pub fn pre_roll_capturing(
    world: &mut World,
    open_with_a_shower: bool,
    mid_shower: Option<&mut Option<World>>,
) -> PreRoll {
    pre_roll_watched(world, open_with_a_shower, mid_shower, &()).expect("nobody cancels an unwatched pre-roll")
}

/// The stages a founding goes through, in order, as a [`FoundingWatch`] hears them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoundingPhase {
    /// The startup settle: the generator's lake finding its hollows.
    Settling,
    /// The opening shower.
    Shower,
    /// The drain after it.
    Draining,
    /// The lake coming to rest.
    LakeRest,
    /// The stream watched before anything is planted.
    StreamWatch,
    /// Plants, logs and founders placed, and the habitat judged.
    Placing,
}

impl FoundingPhase {
    pub const ALL: [FoundingPhase; 6] = [
        FoundingPhase::Settling,
        FoundingPhase::Shower,
        FoundingPhase::Draining,
        FoundingPhase::LakeRest,
        FoundingPhase::StreamWatch,
        FoundingPhase::Placing,
    ];

    /// A short name for logs and the session's progress.
    pub fn name(self) -> &'static str {
        match self {
            FoundingPhase::Settling => "settling",
            FoundingPhase::Shower => "shower",
            FoundingPhase::Draining => "draining",
            FoundingPhase::LakeRest => "lake_rest",
            FoundingPhase::StreamWatch => "stream_watch",
            FoundingPhase::Placing => "placing",
        }
    }

    /// The most ticks this stage can step: its cap. A stage usually ends sooner, when
    /// its water stops moving (the shower when the weather ends it).
    pub fn cap_ticks(self) -> u32 {
        match self {
            FoundingPhase::Settling => SETTLE_CAP,
            FoundingPhase::Shower => SHOWER_CAP,
            FoundingPhase::Draining => DRAIN_CAP,
            FoundingPhase::LakeRest => LAKE_REST_CAP,
            FoundingPhase::StreamWatch => STREAM_WATCH_TICKS,
            FoundingPhase::Placing => 0,
        }
    }
}

/// **Someone following a founding**: told each stage and how many ticks into it the world
/// is, after every tick, and asked after every tick whether to go on. Watching changes
/// nothing about the founding; a `false` from [`FoundingWatch::go_on`] stops it, and the
/// half-founded world is the caller's to throw away. `()` watches nothing.
pub trait FoundingWatch {
    /// Placement try `k` of `of` begins, on `placement_seed` ([`crate::found::found_terrain`]).
    fn attempt(&self, _k: usize, _of: usize, _placement_seed: u64) {}
    /// `phase` has stepped `ticks` ticks so far (0 when it starts).
    fn progress(&self, _phase: FoundingPhase, _ticks: u32) {}
    /// Placement finished; the acceptance check begins.
    fn accepting(&self) {}
    /// The acceptance check finished.
    fn judged(&self) {}
    /// Whether to keep founding; asked after every tick.
    fn go_on(&self) -> bool {
        true
    }
}

impl FoundingWatch for () {}

/// Wall-clock diagnostics kept outside the deterministic founding state.
pub(crate) struct FoundingClock<'a> {
    watcher: &'a dyn FoundingWatch,
    started: std::cell::Cell<std::time::Instant>,
    phase: std::cell::Cell<Option<usize>>,
    since: std::cell::Cell<std::time::Instant>,
    seconds: std::cell::Cell<[f64; 7]>,
}

impl<'a> FoundingClock<'a> {
    pub(crate) fn new(watcher: &'a dyn FoundingWatch) -> Self {
        let started = std::time::Instant::now();
        Self {
            watcher,
            started: std::cell::Cell::new(started),
            phase: std::cell::Cell::new(None),
            since: std::cell::Cell::new(started),
            seconds: std::cell::Cell::new([0.0; 7]),
        }
    }

    fn next(&self, phase: Option<usize>) {
        if self.phase.get() == phase {
            return;
        }
        let now = std::time::Instant::now();
        if let Some(i) = self.phase.replace(phase) {
            let mut seconds = self.seconds.get();
            let elapsed = now.duration_since(self.since.get()).as_secs_f64();
            seconds[i] += elapsed;
            if i < FoundingPhase::ALL.len() {
                eprintln!(
                    "cubarium voxel: founding phase {}={elapsed:.3}s",
                    FoundingPhase::ALL[i].name()
                );
            }
            self.seconds.set(seconds);
        }
        self.since.set(now);
    }

    pub(crate) fn report(&self, seed: u64, attempts: usize) {
        self.next(None);
        let s = self.seconds.get();
        eprintln!(
            "cubarium voxel: founding timing seed={seed} placements={attempts} settle={:.3}s shower={:.3}s drain={:.3}s lake_rest={:.3}s stream_watch={:.3}s placing={:.3}s acceptance={:.3}s total={:.3}s",
            s[0],
            s[1],
            s[2],
            s[3],
            s[4],
            s[5],
            s[6],
            self.started.get().elapsed().as_secs_f64()
        );
    }

    /// Start the clock again from now, every phase at zero: a founding's clock is created
    /// before its water stage, and starts when the first placement try is announced.
    pub(crate) fn restart(&self) {
        let now = std::time::Instant::now();
        self.started.set(now);
        self.since.set(now);
        self.phase.set(None);
        self.seconds.set([0.0; 7]);
    }
}

impl FoundingWatch for FoundingClock<'_> {
    fn attempt(&self, k: usize, of: usize, seed: u64) {
        self.watcher.attempt(k, of, seed);
    }
    fn progress(&self, phase: FoundingPhase, ticks: u32) {
        let i = FoundingPhase::ALL
            .iter()
            .position(|p| *p == phase)
            .expect("known phase");
        self.next(Some(i));
        self.watcher.progress(phase, ticks);
    }
    fn accepting(&self) {
        self.next(Some(6));
        self.watcher.accepting();
    }
    fn judged(&self) {
        self.next(None);
        self.watcher.judged();
    }
    fn go_on(&self) -> bool {
        self.watcher.go_on()
    }
}

/// [`pre_roll_capturing`] with someone watching ([`FoundingWatch`]): exactly the same
/// pre-roll, tick for tick, unless the watcher says stop — then `None`, part way through.
///
/// The world's `[world.founding] water_preroll` picks the pre-roll: **direct**
/// ([`settle_direct`] then [`pre_roll_poured`]: no shower, so `mid_shower` stays empty) or
/// **simulate** (the stepped pre-roll below).
pub fn pre_roll_watched(
    world: &mut World,
    open_with_a_shower: bool,
    mid_shower: Option<&mut Option<World>>,
    watcher: &dyn FoundingWatch,
) -> Option<PreRoll> {
    match world.config().founding.water_preroll {
        WaterPreroll::Simulate => pre_roll_simulated(world, open_with_a_shower, mid_shower, watcher),
        WaterPreroll::Direct => {
            let settle = settle_direct(world, watcher)?;
            pre_roll_poured(world, open_with_a_shower, settle, watcher)
        }
    }
}

/// **The direct founding's settle**: at most `[world.founding] settle_ticks` of the world's
/// own solver, so the sheet `hydrate` laid finds its hollows — the same settle the lake gate
/// reads a simulated founding's world after, here on the world itself. `None` if the
/// watcher stops it.
pub(crate) fn settle_direct(world: &mut World, watcher: &dyn FoundingWatch) -> Option<Settle> {
    let _profile = cubarium_voxel::profile::founding::span("settling");
    watcher.progress(FoundingPhase::Settling, 0);
    if !watcher.go_on() {
        return None;
    }
    let mut ticks = 0u32;
    let settle = world.settle_while(world.config().founding.settle_ticks, |_| {
        ticks += 1;
        watcher.progress(FoundingPhase::Settling, ticks);
        watcher.go_on()
    });
    watcher.go_on().then_some(settle)
}

/// **The direct pre-roll** on a world [`settle_direct`] has settled: no water is stepped. A
/// fresh closed world (`open_with_a_shower`) has its outlet opened, as the stepped pre-roll
/// opens it, and its opening shower **poured** ([`cubarium_voxel::poured::pour`]); every
/// world gets its flood map, which stands in for the deepest water the stepped pre-roll
/// watched each face under. `None` if the watcher stops it.
pub(crate) fn pre_roll_poured(
    world: &mut World,
    open_with_a_shower: bool,
    settle: Settle,
    watcher: &dyn FoundingWatch,
) -> Option<PreRoll> {
    let _profile = cubarium_voxel::profile::founding::span("pre_roll");
    let mut stage = cubarium_voxel::profile::founding::span("support_sites");
    let rain = open_with_a_shower && world.config().closed_water_budget;
    if rain && !world.outlet_open() {
        world.apply(cubarium_voxel::Command::SetOutlet { open: true });
    }
    let sites = support_sites(world);
    stage.next("pour");
    let faces: Vec<(u32, u32, u32)> = sites.iter().map(|s| (s.x, s.y, s.z)).collect();
    let poured = cubarium_voxel::poured::pour(world, rain, &faces);
    if !watcher.go_on() {
        return None;
    }
    Some(PreRoll {
        settle,
        report: PreRollReport {
            ticks: settle.ticks,
            poured_m3: poured.poured_m3,
            flood_faces: poured.flood_faces,
            stream_faces: poured.stream_faces,
            ..PreRollReport::default()
        },
        sites,
        wettest: poured.wettest,
    })
}

/// The stepped pre-roll (`water_preroll = "simulate"`), tick for tick as before
/// FOUNDING-FAST-B, whatever the world's switch says.
pub(crate) fn pre_roll_simulated(
    world: &mut World,
    open_with_a_shower: bool,
    mut mid_shower: Option<&mut Option<World>>,
    watcher: &dyn FoundingWatch,
) -> Option<PreRoll> {
    let _profile = cubarium_voxel::profile::founding::span("pre_roll");
    let mut stage = cubarium_voxel::profile::founding::span("settling");
    let tell = |phase: FoundingPhase, ticks: u32| {
        watcher.progress(phase, ticks);
        watcher.go_on()
    };
    if !tell(FoundingPhase::Settling, 0) {
        return None;
    }
    let mut settle_ticks = 0u32;
    let settle = world.settle_while(SETTLE_CAP, |_| {
        settle_ticks += 1;
        tell(FoundingPhase::Settling, settle_ticks)
    });
    if !watcher.go_on() {
        return None;
    }
    stage.next("support_sites");
    let sites = support_sites(world);
    let mut wettest = vec![0.0f64; sites.len()];
    let watch = |w: &World, wettest: &mut [f64]| {
        let _profile = cubarium_voxel::profile::founding::span("wettest_watch");
        let view = w.view();
        for (d, s) in wettest.iter_mut().zip(&sites) {
            let here = view.water_depth_m(i64::from(s.x), s.y, s.z);
            if here > *d {
                *d = here;
            }
        }
    };
    let mut report = PreRollReport {
        ticks: settle.ticks,
        ..PreRollReport::default()
    };
    if open_with_a_shower && world.config().closed_water_budget {
        if !world.outlet_open() {
            world.apply(cubarium_voxel::Command::SetOutlet { open: true });
        }
        stage.next("shower");
        let before = world.view().ledger.rain_events;
        if !tell(FoundingPhase::Shower, 0) {
            return None;
        }
        // An empty sky cannot open with rain; it rains when it can, in the running world.
        let started = world.open_with_rain();
        let half = (world.config().climate.opening_min_s * 0.5 * f64::from(cubarium_voxel::TICK_HZ))
            .round()
            .max(1.0) as u32;
        let mut ticks = 0u32;
        while started && ticks < SHOWER_CAP {
            world.step();
            ticks += 1;
            watch(world, &mut wettest);
            if !tell(FoundingPhase::Shower, ticks) {
                return None;
            }
            let raining = world.view().is_raining();
            if (ticks >= half || !raining)
                && let Some(slot) = mid_shower.as_deref_mut()
                && slot.is_none()
            {
                *slot = Some(world.clone());
            }
            if !raining {
                break;
            }
        }
        report.opening_shower = started || world.view().ledger.rain_events > before;
        report.shower_ticks = ticks;
        stage.next("draining");
        if !tell(FoundingPhase::Draining, 0) {
            return None;
        }
        let mut drain_ticks = 0u32;
        report.drain = world.settle_while(DRAIN_CAP, |w| {
            watch(w, &mut wettest);
            drain_ticks += 1;
            tell(FoundingPhase::Draining, drain_ticks)
        });
        if !watcher.go_on() {
            return None;
        }
        report.ticks += ticks + report.drain.ticks;
        // **Then the lake comes to rest**, however slowly: founders are placed by the
        // lake the world will have, not by one still filling from under its floor.
        stage.next("lake_rest");
        if !tell(FoundingPhase::LakeRest, 0) {
            return None;
        }
        report.lake_rest_ticks = rest_the_lake(world, |w, k| {
            watch(w, &mut wettest);
            tell(FoundingPhase::LakeRest, k)
        });
        if !watcher.go_on() {
            return None;
        }
        report.ticks += report.lake_rest_ticks;
    }
    // **Watch the stream before planting in its way.** `settle` converges on the world's
    // stored volume and its wet-cell count, and under river re-entry both are constant
    // while the water is still *moving*: a spill front can be half way down the cascade
    // when the settle reports itself converged. Founders placed on the faces it is about
    // to reach drown in the first seconds — measured on `default`, an umbrellafrond under
    // 0.99 m one tick after seeding and a velvetpad under 0.19 m twelve ticks later, both
    // bone dry when they were planted.
    stage.next("stream_watch");
    if !tell(FoundingPhase::StreamWatch, 0) {
        return None;
    }
    for k in 0..STREAM_WATCH_TICKS {
        world.step();
        watch(world, &mut wettest);
        if !tell(FoundingPhase::StreamWatch, k + 1) {
            return None;
        }
    }
    report.ticks += STREAM_WATCH_TICKS;
    Some(PreRoll {
        settle,
        report,
        sites,
        wettest,
    })
}

/// Seed the habitat on a world that has had its [`pre_roll`]. Every eligibility gate
/// reads the world as the pre-roll left it, and every water gate reads the deepest water
/// the pre-roll saw.
pub fn seed_pre_rolled(
    world: &mut World,
    flora: &mut Flora,
    fauna: &mut Fauna,
    pre: &PreRoll,
    founder_counts: [usize; Founder::COUNT],
) -> Seeded {
    seed_pre_rolled_watched(world, flora, fauna, pre, founder_counts, &())
}

pub(crate) fn seed_pre_rolled_watched(
    world: &mut World,
    flora: &mut Flora,
    fauna: &mut Fauna,
    pre: &PreRoll,
    founder_counts: [usize; Founder::COUNT],
    watcher: &dyn FoundingWatch,
) -> Seeded {
    seed_pre_rolled_reserved(world, flora, fauna, pre, founder_counts, &Reserved::default(), watcher)
}

/// Already placed authored life: counts are deducted after land scaling.
#[derive(Default)]
pub struct Reserved {
    pub faces: rustc_hash::FxHashSet<Site>,
    pub bodies: [usize; Founder::COUNT],
    pub packs: [usize; Founder::COUNT],
    pub stands: [usize; Species::COUNT],
}
impl Reserved {
    pub fn of(flora: &Flora, fauna: &Fauna) -> Self {
        let mut r = Self::default();
        for s in flora.view().stands { r.faces.insert(s.site); r.stands[s.species.index()] += 1; }
        for c in flora.view().field.cells() { r.faces.insert(c.site); for s in &c.stocks { r.stands[s.species.index()] += 1; } }
        for a in fauna.view().animals {
            r.faces.insert(a.site);
            if let Some(f) = a.founder { r.bodies[f.index()] += 1; }
        }
        for c in fauna.view().clutches { r.faces.insert(c.site); }
        for g in flora.view().ground.iter().filter(|g| !g.seeds.is_empty()) { r.faces.insert(g.site); }
        for s in flora.view().field.seeds() { r.faces.insert(s.site); }
        r.faces.extend(fauna.animals().iter().filter_map(|a| fauna.den_of(a.id)));
        for group in cubarium_voxel_fauna::social::groups(fauna).groups {
            if let Some(f) = fauna.view().animal(group.label).and_then(|a| a.founder) {
                r.packs[f.index()] += 1;
            }
        }
        r
    }
}

/// **The roster a founding opens** (arrival by capacity, [`crate::arrival::open`]): for every
/// lineage on the roster ([`crate::arrival::on_roster`]) with a count `wanted` (the founding
/// table at this world's land), its group in `founding_count`'s units and its state:
/// [`ArrivalState::Arrived`] when `present` (life authored onto the map before the founding,
/// in the same units) is above zero, else [`ArrivalState::Pending`]. The group is the
/// lineage's `arrival_group`, else its count (the rimling's no more than its count); the
/// skewgaze's is one pair, and it stays off the roster when its count is below two. Every
/// other lineage is [`ArrivalState::Off`]. The founding and the re-founding of a save
/// ([`crate::refound`]) both read it.
///
/// [`ArrivalState::Arrived`]: cubarium_voxel_fauna::arrival::ArrivalState::Arrived
/// [`ArrivalState::Pending`]: cubarium_voxel_fauna::arrival::ArrivalState::Pending
/// [`ArrivalState::Off`]: cubarium_voxel_fauna::arrival::ArrivalState::Off
pub(crate) fn roster_groups(
    config: &cubarium_voxel_fauna::FaunaConfig,
    wanted: &[usize; Founder::COUNT],
    present: &[usize; Founder::COUNT],
) -> [(cubarium_voxel_fauna::arrival::ArrivalState, usize); Founder::COUNT] {
    use cubarium_voxel_fauna::arrival::ArrivalState;
    let mut roster = [(ArrivalState::Off, 0usize); Founder::COUNT];
    for f in Founder::ALL {
        let i = f.index();
        let phys = config.founder(f);
        if wanted[i] == 0 || !crate::arrival::on_roster(phys) {
            continue;
        }
        let group = if f == Founder::Skewgaze {
            if wanted[i] < 2 {
                continue;
            }
            2
        } else {
            let group = if phys.arrival_group > 0 { phys.arrival_group } else { wanted[i] };
            if f == Founder::Rimling { group.min(wanted[i]) } else { group }
        };
        roster[i] = if present[i] > 0 { (ArrivalState::Arrived, group) } else { (ArrivalState::Pending, group) };
    }
    roster
}

pub(crate) fn seed_pre_rolled_reserved(
    world: &mut World, flora: &mut Flora, fauna: &mut Fauna, pre: &PreRoll,
    founder_counts: [usize; Founder::COUNT], reserved: &Reserved, watcher: &dyn FoundingWatch,
) -> Seeded {
    let _profile = cubarium_voxel::profile::founding::span("placement");
    let mut stage = cubarium_voxel::profile::founding::span("land_and_sky");
    watcher.progress(FoundingPhase::Placing, 0);
    // The founding table at this world's size: every count, and every plant species'
    // founder cap below, scaled by the dry support area over the table's own
    // (`FoundingConfig::reference_land_m2`; 1 when it is zero).
    let land = land_m2(world, &pre.sites);
    let scale = land_scale(&fauna.config().founding, land);
    let founder_counts = scaled_founder_counts(fauna.config(), founder_counts, scale);
    let wanted = founder_counts;
    let present: [usize; Founder::COUNT] = std::array::from_fn(|i| match fauna.config().founder(Founder::ALL[i]).founding {
        cubarium_voxel_fauna::Founding::Pack => reserved.packs[i],
        cubarium_voxel_fauna::Founding::Pods => usize::from(crate::arrival::rimlings_present(fauna)),
        cubarium_voxel_fauna::Founding::Clutches => fauna.view().clutches.iter().filter(|c| c.lineage == Founder::ALL[i]).count(),
        _ => reserved.bodies[i],
    });
    let mut founder_counts: [usize; Founder::COUNT] = std::array::from_fn(|i| founder_counts[i].saturating_sub(present[i]));
    // **Arrival by capacity** (the default, [`crate::arrival`]): no animal lineage the
    // founding would place is placed now. Each goes on the pending roster with its group,
    // and the acceptance asks for none of it. Life authored onto the map counts as arrived.
    let mut accept_wanted = wanted;
    let mut roster = [(cubarium_voxel_fauna::arrival::ArrivalState::Off, 0usize); Founder::COUNT];
    let by_capacity = fauna.config().founding.arrival.by_capacity();
    if by_capacity {
        roster = roster_groups(fauna.config(), &wanted, &present);
        for f in Founder::ALL {
            let i = f.index();
            if wanted[i] == 0 || !crate::arrival::on_roster(fauna.config().founder(f)) {
                continue;
            }
            founder_counts[i] = 0;
            accept_wanted[i] = present[i];
        }
    }
    let founder_counts = founder_counts;
    let scaled_cap = |cap: u32| scaled_count(cap as usize, scale);
    let mut seeded = Seeded {
        settle: pre.settle,
        pre_roll: pre.report,
        land_m2: land,
        land_scale: scale,
        wanted,
        ..Seeded::default()
    };
    let organic_before = flora.view().ledger.seeded_organic_in
        + flora.view().ledger.deposited_organic_in
        + fauna.view().ledger.introduced_organic_in;

    // Every **support face**, not the skyline: a hollow's floor is a place to live, and
    // since slice 2b the rings have them (caves plan, "Ecology and presentation
    // follow-ups"). Sky visibility is read once per site and then carried, so a crown
    // placed here shades the sites under it for every species chosen after it. Since
    // package 4 the face checked is the face planted (`Command::SeedOnFace`).
    let sites = &pre.sites;
    let wettest = &pre.wettest;
    let Some(highest_y) = sites.iter().map(|s| s.y).max() else {
        if by_capacity {
            crate::arrival::open(world, flora, fauna, roster, wanted);
            seeded.pending = roster.map(|(state, group)| if state == cubarium_voxel_fauna::arrival::ArrivalState::Pending { group } else { 0 });
        }
        watcher.accepting();
        stage.next("acceptance");
        seeded.acceptance = accept(world, flora, fauna, founder_counts);
        watcher.judged();
        return seeded;
    };
    let mut sky = site_sky(world, sites, ComputeTaskPool::try_get().map(|p| &**p));
    let first_sites = first_site_indices(sites);
    // Terrain sky alone, before any crown placed below shades it: what darkness reads.
    let terrain_sky = sky.clone();
    let area = world.config().cell_area();
    let rise = (STEP_M / world.config().voxel_m).floor().max(1.0) as u32;
    let founding = flora.config().clone();
    let spacing = (founding.founder_patch_spacing_m / world.config().voxel_m)
        .round()
        .max(1.0) as u32;
    let fractions = founding.founder_wood_fractions;
    let log_organic = founding.founder_log_organic;
    let wrap = world.config().wrap();
    let voxel_m = world.config().voxel_m;
    let mut occupied: Vec<_> = reserved.faces.iter().copied().collect();
    occupied.sort_unstable();
    let mut taken = TakenSites::from(occupied.clone());
    // The lake, read once: a species that needs standing water is offered only its banks.
    let lake = lake_cells(world);

    // The producers. Suitability is the **flora layer's own** establishment gates
    // plus its adult-upkeep check — a seed gate alone does not establish that a founder
    // can keep itself standing — and the terrain-sector proxy only decides which species
    // *prefers* a site it is already allowed to live on.
    stage.next("producers");
    let site_indices: Vec<_> = (0..sites.len()).collect();
    for species in PRODUCERS {
        let _species = cubarium_voxel::profile::founding::span(species.name());
        let sc = flora.config().species(species).clone();
        let (per_m2, patch_size, cap) = (
            sc.founder_per_m2,
            sc.founder_colony as usize,
            scaled_cap(sc.founder_cap),
        );
        let mut pool: Vec<Site> = Vec::new();
        {
            let view = world.view();
            // Standing-water species still use the unchanged lasting-lake margin gate.
            let eligible = ordered_map(&site_indices, compute_pool(), |&i| {
                let site = sites[i];
                !(wettest[i] > sc.drown_depth_m) && suitable(&view, site, &sc, sky[i])
                    && (!(sc.water_depth_min_m > 0.0) || lake_margin(&view, &lake, site))
            });
            for (&site, eligible) in sites.iter().zip(eligible) {
                if !eligible { continue; }
                seeded.eligible_by_species[species.index()] += 1;
                if !taken.contains(&site) { pool.push(site); }
            }
            // Preferred ground first, so the picture stays banded by landform, then the
            // rest of the habitat the species is welcome in.
            pool.sort_by_cached_key(|s| {
                let preferred = prefers(&view, *s, highest_y) == species;
                (!preferred, s.y, s.x, s.z)
            });
        }
        let want = ((pool.len() as f64 * area * per_m2).round() as usize)
            .min(cap).saturating_sub(reserved.stands[species.index()])
            .min(pool.len());
        seeded.pool_by_species[species.index()] = pool.len();
        seeded.asked_by_species[species.index()] = want;
        // ROCK-FOUNDERS: a species that spreads its colonies over its habitat looks for
        // their anchors along a stride of that order; 0 keeps the pool as it is.
        if sc.founder_spread > 0.0 {
            pool = spread_order(&pool, want, patch_size, sc.founder_spread);
        }
        let wood_max = sc.wood_max;
        // STONECUSHION-2: a face refused here is replaced by the colony's next face
        // (`place_colonies`), so the species gets the `want` founders it asked for.
        let mut placed = 0usize;
        place_colonies(&pool, want, patch_size, spacing, wrap, rise, |site| {
            // The light may have gone since the pool was built: a crown placed two
            // founders ago can shade this one out.
            let Some(&k) = first_sites.get(&site) else {
                return false;
            };
            if sky[k] < sc.establish_light_min || adult_light_cover(&sc, sky[k]) < 1.0 {
                return false;
            }
            let wood = fractions[placed % fractions.len()] * wood_max;
            if !flora.apply(
                world,
                FloraCommand::SeedOnFace {
                    site,
                    species,
                    wood,
                },
            ) {
                return false;
            }
            placed += 1;
            taken.push(site);
            seeded.stands += 1;
            seeded.stands_by_species[species.index()] += 1;
            shade_under(
                sites,
                &mut sky,
                site,
                &sc,
                wood,
                wrap,
                voxel_m,
                founding.founder_canopy_shade,
            );
            true
        });
    }

    // The decomposer grove: the founder logs first, then the fungus (MYC-SWITCH, rule 9 of
    // `design/glowcap-troops-plan-2026-12-14.md`). A fresh world has no dead wood and no
    // litter, so the logs are laid where the glowcap founders used to stand — shaded faces,
    // `dark_founder_share` of them on the darkest — and then the mycelium networks are
    // founded on the best faces (logs and dark floors first, `found_spacing_m` apart). No
    // glowcap stand is founded: the glowcap is its networks now.
    // The gates read the terrain sky, which is what darkness is defined on.
    stage.next("fungus");
    let mut taken_fungus = TakenSites::from(occupied);
    let sc = flora.config().species(Species::Glowcap).clone();
    // Check the cap's actual exposure at every possible founder size, through the
    // same layer-weighted shade law the living stand reads. The terrain darkness
    // gate alone admits log-fed mushrooms in open sun.
    let mut exposure = vec![0.0f64; sites.len()];
    for fraction in fractions {
        let candidates: Vec<_> = sites
            .iter()
            .map(|&site| (site, fraction * sc.wood_max))
            .collect();
        for (bound, light) in exposure
            .iter_mut()
            .zip(flora.glowcap_founder_light(world, &candidates))
        {
            *bound = bound.max(light);
        }
    }
    let mut pool: Vec<Site> = Vec::new();
    let mut dark_pool: Vec<(Site, f64)> = Vec::new();
    {
        let view = world.view();
        for (i, site) in sites.iter().enumerate() {
            if wettest[i] > sc.drown_depth_m || exposure[i] > sc.sun_shade_max {
                continue;
            }
            // The substrate is the log this seeder is about to lay, so the gate is asked
            // with it in hand; everything else is read off the world as it stands.
            let gates =
                establishment_gates_with_sky(&view, *site, &sc, terrain_sky[i], log_organic, 0.0);
            let on_log = gates.passes()
                && view.material_at(i64::from(site.x), site.y, site.z) == Material::Soil;
            // Legacy seep admits bare dark faces; required-carbon founders get the
            // same log parcel as the ordinary substrate founders below.
            let bare = establishment_gates_with_sky(&view, *site, &sc, terrain_sky[i], 0.0, 0.0);
            let dark = sc.dark_founder_share > 0.0
                && if sc.substrate_required {
                    sc.dark_establish_min > 0.0
                        && gates.darkness >= sc.dark_establish_min
                        && gates.passes()
                } else {
                    bare.passes()
                };
            if on_log || dark {
                seeded.eligible_by_species[Species::Glowcap.index()] += 1;
            }
            if taken_fungus.contains(site) {
                continue;
            }
            if on_log {
                pool.push(*site);
            }
            if dark {
                dark_pool.push((*site, bare.darkness));
            }
        }
    }
    let (per_m2, patch_size, cap) = (
        sc.founder_per_m2,
        sc.founder_colony as usize,
        scaled_cap(sc.founder_cap),
    );
    let habitat = seeded.eligible_by_species[Species::Glowcap.index()];
    let want = ((habitat as f64 * area * per_m2).round() as usize).min(cap).saturating_sub(reserved.stands[Species::Glowcap.index()]);
    // The darkest first; ties in the pool's own low-to-high order.
    dark_pool.sort_by(|a, b| b.1.total_cmp(&a.1));
    let dark_pool: Vec<Site> = dark_pool.into_iter().map(|d| d.0).collect();
    let dark_want = ((sc.dark_founder_share.clamp(0.0, 1.0) * want as f64).round() as usize)
        .min(dark_pool.len());
    let mut dark_placed = 0usize;
    for site in colonies(&dark_pool, dark_want, patch_size, spacing, wrap, rise) {
        if sc.substrate_required {
            if !flora.deposit(
                site,
                Deposit {
                    kind: DepositKind::DeadWood,
                    organic: log_organic,
                    mineral: sc.n_tissue * log_organic,
                    energy: sc.energy_density * log_organic,
                },
            ) {
                continue;
            }
            seeded.logs += 1;
            seeded.dark_logs += 1;
        }
        taken_fungus.push(site);
        dark_placed += 1;
    }
    pool.retain(|s| !taken_fungus.contains(s));
    let want = want.saturating_sub(dark_placed).min(pool.len());
    for site in colonies(&pool, want, patch_size, spacing, wrap, rise) {
        if !flora.deposit(
            site,
            Deposit {
                kind: DepositKind::DeadWood,
                organic: log_organic,
                mineral: sc.n_tissue * log_organic,
                energy: sc.energy_density * log_organic,
            },
        ) {
            continue;
        }
        seeded.logs += 1;
        taken_fungus.push(site);
    }
    seeded.networks = flora.found_mycelium(world);

    stage.next("crop_and_light");
    flora.stagger_founder_crops(world);
    flora.refresh_founder_light(world);

    // Latticevine founders (D15 Revision 2): soil at the foot of a wall or on a ledge's
    // lip, as many as `FloraConfig::latticevine.founders` asks for.
    stage.next("vines");
    seeded.vines = flora.seed_vine_founders(world);

    // Glassfilm at founding (roster R2b): a flora knob, off by default so co-training
    // worlds do not change; the live presets turn it on. The film goes on every
    // wet-eligible face of the pre-rolled world before the animals are founded.
    stage.next("film");
    if flora.config().seed_film_at_founding {
        seeded.film_sites = flora.seed_film(world);
    }

    // The **sensed founder lineages**, which is what walks this habitat now. Bodies
    // arrive grown and full ([`founder_arrival`]): a full reserve, and a body's
    // worth of buffer to find food with at the shipped mass.
    // The seeder installs each lineage's own observation-only heuristic through the
    // fauna layer's ordinary controller boundary, and registers it as that lineage's
    // **birth factory** too, so a founder born here is handed a fresh controller of its
    // parent's kind instead of resting for ever while paying upkeep.
    //
    // These heuristics also drive the ambient run by default. An explicit
    // `--founder-policy` replaces the named lineage's factory and standing bodies.
    stage.next("heuristics");
    install_heuristics(fauna);
    stage.next("animals");

    // **Founders only where they can live** (decisions §8). Each lineage's walkable
    // components are read on its own adult body, wade depth and climb, with the food a
    // mouth reaches from each; a component takes founders only while its stock covers
    // `N` founder-hours of upkeep for every one of them, and (shredder) only if a living
    // producer of its renewable food is rooted in it.

    // Every lineage in [`Founder::ALL`] order, by its physiology's founding mode and
    // site ([`cubarium_voxel_fauna::Founding`], [`cubarium_voxel_fauna::FoundingSite`]);
    // a count of 0 founds nothing.
    // From here to acceptance only flora/fauna change. The borrow keeps the
    // material and free-water arrays immutable for every cached geometry label.
    let mut routes = FoundingRoutes::new(world);
    for founder in Founder::ALL {
        let _lineage = cubarium_voxel::profile::founding::enabled().then(||
            cubarium_voxel::profile::founding::span(&format!("lineage_{}", founder.index())));
        let want = founder_counts[founder.index()];
        let phys = *fauna.config().founder(founder);
        match phys.founding {
            cubarium_voxel_fauna::Founding::Bodies => {}
            // The founding egg bank, in the prey's components (§2.9, §2.13): no adults.
            // R3: `want` packs ([`introduce_packs`]'s placement), each `pack_size` adults
            // arriving as founders do, on a covered den near its founding point.
            cubarium_voxel_fauna::Founding::Pack => {
                if want > 0 {
                    let size = phys.pack.map_or(0, |t| t.pack_size);
                    let before = fauna
                        .view()
                        .animals
                        .iter()
                        .filter(|a| a.founder == Some(founder))
                        .count();
                    let stores = founder_arrival(&fauna.config().founding);
                    let _ = found_packs(world, flora, fauna, founder, want, stores, None);
                    let after = fauna
                        .view()
                        .animals
                        .iter()
                        .filter(|a| a.founder == Some(founder))
                        .count();
                    seeded.founders[founder.index()] += after - before;
                    seeded.shortfall[founder.index()] =
                        (want * size).saturating_sub(seeded.founders[founder.index()]);
                }
                continue;
            }
            cubarium_voxel_fauna::Founding::Clutches => {
                if want > 0 {
                    match bury_founding_clutches(world, flora, fauna, founder, want) {
                        Ok(eggs) => seeded.founding_eggs += eggs,
                        Err(why) => seeded.founding_bank_refused = Some(why),
                    }
                }
                continue;
            }
            // COLONY C3 (`design/colony-plan-2026-10-18.md` §4): the tree-guard colonies, one
            // per crowned vaulttree and uncovered big vine, while `fauna.colony.found_per_host`
            // is on (the default); `founding_count` is not read. Last in `Founder::ALL`, so the
            // larvae are already on their hosts.
            cubarium_voxel_fauna::Founding::PerHost => {
                if fauna.config().colony.found_per_host {
                    seeded.founders[founder.index()] += fauna.found_colonies(world, flora);
                }
                continue;
            }
            cubarium_voxel_fauna::Founding::Pods => {
                if want > 0 {
                    arrive_rimlings(world, flora, fauna, want);
                }
                continue;
            }
        }
        if want == 0 {
            continue;
        }
        if founder == Founder::Skewgaze {
            seeded.founders[founder.index()] += arrive(world, flora, fauna, founder, want);
            seeded.shortfall[founder.index()] = want.saturating_sub(seeded.founders[founder.index()]);
            continue;
        }
        // Every lineage left is founded as bodies ([`place_bodies`]), each arriving grown
        // and full ([`founder_arrival`]).
        let stores = vec![founder_arrival(&fauna.config().founding); want];
        let births_before = fauna.view().ledger.births;
        let placed = place_bodies_reserved(
            world,
            flora,
            fauna,
            founder,
            &stores,
            sites,
            wettest,
            &mut taken,
            usize::MAX,
            &mut routes,
            &reserved.faces,
            None,
        );
        // CONTRACTS (behaviour-AI §11.6): founders placed together are one family, recorded
        // as sisters of a founding mother.
        if phys.founding_together {
            let ids: Vec<u64> = fauna
                .view()
                .animals
                .iter()
                .filter(|a| a.founder == Some(founder) && a.id >= births_before)
                .map(|a| a.id)
                .collect();
            if let Some(&first) = ids.first() {
                fauna.record_founding_family(&ids, first);
            }
        }
        // LARVA (design/larva-nuts-plan-2026-10-12.md §3): a larva lineage's founders arrive
        // with larvae already on the hosts nearest them, at ages staggered over the time to
        // emergence, so adults emerge from the first hour rather than from h4-5.
        if phys.larva.is_some() && placed.placed > 0 {
            let _ = fauna.found_larvae(world, flora, founder);
        }
        seeded.founders[founder.index()] += placed.placed;
        seeded.litter_tiles += placed.litter_tiles;
        seeded.shortfall[founder.index()] = want.saturating_sub(seeded.founders[founder.index()]);
    }

    // **Founders arrive fed** (the founding fix, 2026-10-08), as they arrive with a full
    // reserve: every seeded founder's stomach at `founding.arrival_stomach · K`. On the
    // introduction's `s0 · K` they sat on their appetite floor and every lineage opened
    // with an eating bout, the Veilhound pack with a hunt in minute 1.
    stage.next("arrival_and_ledger");
    arrive_fed(fauna);
    if by_capacity {
        crate::arrival::open(world, flora, fauna, roster, wanted);
        seeded.pending = roster.map(|(state, group)| if state == cubarium_voxel_fauna::arrival::ArrivalState::Pending { group } else { 0 });
    }

    seeded.imported_organic = flora.view().ledger.seeded_organic_in
        + flora.view().ledger.deposited_organic_in
        + fauna.view().ledger.introduced_organic_in
        - organic_before;
    watcher.accepting();
    stage.next("acceptance");
    for i in 0..Founder::COUNT { seeded.founders[i] += reserved.bodies[i]; }
    for i in 0..Species::COUNT { seeded.stands_by_species[i] += reserved.stands[i]; }
    seeded.stands += reserved.stands.iter().sum::<usize>();
    seeded.acceptance = accept_cached(world, flora, fauna, accept_wanted, &mut routes);
    watcher.judged();
    seeded
}

/// **Founded at its own nest site, never by a body's founding-site rule** (RS-ARRIVAL): the
/// skewgaze arrives as one bonded pair at a free crowned vaulttree
/// ([`cubarium_voxel_fauna::skewgaze::arrival_site`], [`cubarium_voxel_fauna::skewgaze::found_pair`]).
/// An absent site means "not yet", never "this terrain is unfit", and its food (rimlings) is
/// read by arrival readiness: the terrain gate, the placement-retry verdict and the acceptance
/// check do not judge it by the perches its inherited `FoundingSite::NearNectar` would ask for.
pub(crate) fn founded_at_nest_site(founder: Founder) -> bool {
    founder == Founder::Skewgaze
}

/// A cheap upper bound before water runs: some dry/clear body face and some enabled
/// source of this lineage's renewable food must exist. Water and future canopy shade
/// are deliberately allowed to improve, so this never rejects merely dry raw soil.
pub(crate) fn terrain_food_refusal(
    world: &World,
    layers: &crate::found::LayerConfig,
    counts: [usize; Founder::COUNT],
    sites: &[Site],
) -> Option<crate::found::TerrainRejection> {
    let _profile = cubarium_voxel::profile::founding::span("terrain_food_refusal");
    use cubarium_voxel_fauna::{Food, Founding, FoundingSite};
    use crate::found::TerrainRejection;
    let view = world.view();
    let scale = land_scale(&layers.fauna.founding, land_m2(world, sites));
    // A source on a clear body face is already in some reachable component. This
    // cheap path answers ordinary viable terrain without building routes or mouth maps.
    // Awkward terrain falls back to the same mouth-column scan as live feeding.
    let mut potential: Vec<Vec<Option<bool>>> = vec![vec![None; sites.len()]; Species::COUNT];
    for lineage in Founder::ALL {
        let wanted = scaled_founder_counts(&layers.fauna, counts, scale)[lineage.index()];
        let phys = layers.fauna.founder(lineage);
        if wanted == 0 || phys.founding != Founding::Bodies || founded_at_nest_site(lineage) { continue; }
        let body = phys.adult_body();
        let radius = body.footprint_radius();
        let room = body.headroom_voxels(world.config().voxel_m);
        let body_faces: Vec<usize> = sites.iter().enumerate().filter_map(|(i, s)| {
            let z = (f64::from(s.z) + 0.5) * world.config().voxel_m;
            // Clear of a ring's front and back by the footprint; a torus has neither.
            let inside = world.config().topology.wraps_z()
                || (z >= radius && z <= f64::from(world.config().depth) * world.config().voxel_m - radius);
            (inside && has_headroom(&view, i64::from(s.x), s.y, s.z, room)).then_some(i)
        }).collect();
        let foods: Vec<Species> = PRODUCERS.into_iter().filter(|&species| {
            let sc = layers.flora.species(species);
            let enabled = sc.founder_per_m2 > 0.0 && scaled_count(sc.founder_cap as usize, scale) > 0;
            enabled && if phys.founding_site == FoundingSite::NearNectar {
                sc.nectar_per_s > 0.0
            } else if phys.glider.is_some() {
                sc.fruit_per_s > 0.0
            } else if phys.founding_site == FoundingSite::LitterBed {
                sc.senescence > 0.0
            } else { phys.diet.accepts(sc.trophic) }
        }).collect();
        // MYC-SWITCH: the glowcap is its mycelium networks, never a stand. A cap-tissue diet's
        // source is a face rule 9 founds a network on with nothing laid on it yet; the
        // founder logs and the litter to come only add to those.
        let mycelium = phys.diet.eats(Food::CapTissue)
            && phys.founding_site != FoundingSite::NearNectar && phys.glider.is_none();
        let mut source_at = |i: usize| foods.iter().any(|&species| {
            let sc = layers.flora.species(species);
            *potential[species.index()][i].get_or_insert_with(|| {
                let site = sites[i];
                let sky = view.sky_visibility(i64::from(site.x), site.y, site.z);
                let gates = establishment_gates_with_sky(&view, site, sc, sky,
                    layers.flora.founder_log_organic, 0.0);
                // Rain changes moisture, flooding and aeration, but cannot add root
                // soil or terrain light. Log substrate is supplied by founding itself.
                gates.light_ok && gates.substrate_ok
                    && (gates.soil_voxels > 0 || sc.damp_available(None, gates.darkness).is_some())
            })
        }) || (mycelium && *potential[Species::Glowcap.index()][i].get_or_insert_with(|| {
            cubarium_voxel_flora::mycelium_founds_bare(&layers.flora, &view, sites[i])
        }));
        let mut plant_food = body_faces.iter().copied().any(&mut source_at);
        if !plant_food && !body_faces.is_empty() {
            let sources: Vec<_> = (0..sites.len()).filter(|&i| source_at(i)).map(|i| sites[i]).collect();
            if phys.founding_site == FoundingSite::LitterBed
                || phys.founding_site == FoundingSite::NearNectar || phys.glider.is_some() {
                // Litter is deposited at the body, flyers leave their perch, and gliders
                // reach hanging fruit. Do not impose a walker's mouth on these diets.
                plant_food = !sources.is_empty();
            } else if !sources.is_empty() {
                let columns: std::collections::HashSet<_> = sources.iter().map(|s| (i64::from(s.x), s.z)).collect();
                // Water may drain before placement; do not let today's wade gate
                // remove a possible future route. Otherwise use the shared mouth map.
                if body_faces.iter().any(|&i| view.water_depth_m(i64::from(sites[i].x), sites[i].y, sites[i].z) > phys.wade_depth_m(&body)) {
                    plant_food = true;
                } else {
                    let map = RouteMap::for_founder(&view, phys);
                    plant_food = (0..map.faces.len()).any(|i| map.mouth_columns(i).iter()
                        .any(|&(x, z)| columns.contains(&(x.rem_euclid(i64::from(view.config.width)), z))));
                }
            }
        }
        let cover_food = layers.flora.latticevine.founders > 0
            && (phys.founding_site == FoundingSite::NearNectar || phys.glider.is_some());
        let film_food = phys.diet.eats(Food::Film) && layers.flora.seed_film_at_founding;
        let starter_food = phys.founding_site == FoundingSite::LitterBed
            && layers.fauna.founding.starter_litter_organic > 0.0;
        if body_faces.is_empty() || !(plant_food || cover_food || film_food || starter_food) {
            return Some(TerrainRejection::NoReachableFoodCapacity { lineage, available: 0, wanted });
        }
    }
    None
}

/// After placement retries, distinguish inadequate habitat from an unlucky placement.
/// Only a lineage's missing stock or clear perches can justify drawing new terrain.
pub(crate) fn food_capacity_refusal(world: &World, flora: &Flora, fauna: &Fauna, seeded: &Seeded) -> Option<crate::found::TerrainRejection> {
    let _profile = cubarium_voxel::profile::founding::span("food_capacity_refusal");
    use crate::found::TerrainRejection;
    use cubarium_voxel_fauna::{Founding, FoundingSite};
    let view = world.view();
    let fv = flora.view();
    for founder in Founder::ALL {
        let wanted = seeded.wanted[founder.index()];
        if wanted == 0 || seeded.shortfall[founder.index()] == 0 { continue; }
        let phys = fauna.config().founder(founder);
        if phys.founding != Founding::Bodies || founded_at_nest_site(founder) { continue; }
        if phys.founding_site == FoundingSite::NearNectar || phys.glider.is_some() {
            return Some(TerrainRejection::NoFoodPerches { lineage: founder });
        }
        let graph = RouteGraph::for_founder(&view, phys, fauna.config().founding.clearance_margin_m);
        let (_, food) = food_on_graph(&view, &fv, phys, &graph);
        let need = fauna.config().founding.accept_founder_hours * founding_upkeep_per_hour(phys);
        let mut available = 0usize;
        for (&component, f) in &food {
            if component == usize::MAX { continue; }
            if phys.founding_site == FoundingSite::LitterBed && f.producers == 0 { continue; }
            // Starter litter is deposited at each shredder's own founder face.
            let effective_need = if phys.founding_site == FoundingSite::LitterBed {
                (need - fauna.config().founding.starter_litter_organic).max(0.0)
            } else { need };
            let capacity = (1..=wanted).take_while(|&n| covers(phys, *f, effective_need, n)).last().unwrap_or(0);
            available = available.saturating_add(capacity);
        }
        if available < wanted {
            return Some(TerrainRejection::NoReachableFoodCapacity { lineage: founder, available, wanted });
        }
    }
    None
}

/// What [`place_bodies`] did for one lineage.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BodyPlacement {
    /// Faces the lineage's rule chose (at most the bodies asked for).
    pub chosen: usize,
    /// Introductions tried on them (at most `max_attempts`).
    pub attempted: usize,
    /// Bodies the layer accepted.
    pub placed: usize,
    /// Their ids, in placement order.
    pub ids: Vec<u64>,
    /// Starter litter tiles laid (a litter-bed lineage's).
    pub litter_tiles: usize,
    /// The shared region fell below the requested minimum; the largest food-covering
    /// region was used and the shortfall logged instead of dropping the family.
    pub region_fallback: bool,
}

/// One introduction on `site` of body `k` of `want`, if the attempt budget allows:
/// `None` once it is spent, else whether the layer took the body.
#[allow(clippy::too_many_arguments)]
fn attempt(
    out: &mut BodyPlacement,
    world: &World,
    fauna: &mut Fauna,
    founder: Founder,
    site: Site,
    k: usize,
    want: usize,
    stores: &[StartingStores],
    max_attempts: usize,
) -> Option<bool> {
    if out.attempted >= max_attempts {
        return None;
    }
    out.attempted += 1;
    let ok = introduce_founder(world, fauna, founder, site, spread_heading(k, want), stores[k]);
    if ok {
        out.ids.push(fauna.view().ledger.births - 1);
    }
    Some(ok)
}

/// **One body-founded lineage's bodies**, by its founding site rule (the seeder's own
/// placement, [`seed_pre_rolled`]): `stores.len()` bodies, body `k` arriving with
/// `stores[k]`, on `sites` (the support faces, with `wettest` the deepest water each has
/// stood under), never on a face in `taken` where the rule keeps faces apart. At most
/// `max_attempts` introductions are tried; a refused one is not retried elsewhere.
#[allow(clippy::too_many_arguments)]
pub fn place_bodies(
    world: &World,
    flora: &mut Flora,
    fauna: &mut Fauna,
    founder: Founder,
    stores: &[StartingStores],
    sites: &[Site],
    wettest: &[f64],
    taken: &mut Vec<Site>,
    max_attempts: usize,
) -> BodyPlacement {
    let mut routes = FoundingRoutes::new(world);
    let mut occupied = TakenSites::from(std::mem::take(taken));
    let out = place_bodies_cached(world, flora, fauna, founder, stores, sites, wettest, &mut occupied, max_attempts, &mut routes);
    *taken = occupied.ordered;
    out
}

fn place_bodies_cached(
    world: &World,
    flora: &mut Flora,
    fauna: &mut Fauna,
    founder: Founder,
    stores: &[StartingStores],
    sites: &[Site],
    wettest: &[f64],
    taken: &mut TakenSites,
    max_attempts: usize,
    routes: &mut FoundingRoutes<'_>,
) -> BodyPlacement {
    place_bodies_reserved(world, flora, fauna, founder, stores, sites, wettest, taken, max_attempts, routes, &FxHashSet::default(), None)
}

#[allow(clippy::too_many_arguments)]
fn place_bodies_reserved(world: &World, flora: &mut Flora, fauna: &mut Fauna, founder: Founder,
    stores: &[StartingStores], sites: &[Site], wettest: &[f64], taken: &mut TakenSites,
    max_attempts: usize, routes: &mut FoundingRoutes<'_>, reserved: &FxHashSet<Site>,
    near: Option<&FxHashSet<Site>>,
) -> BodyPlacement {
    // A re-founding's narrowed pool ([`arrive_near`]): every rule below picks only among
    // these faces when given.
    let near_ok = |s: &Site| near.is_none_or(|n| n.contains(s));
    let _profile = cubarium_voxel::profile::founding::span("place_bodies");
    let want = stores.len();
    let mut out = BodyPlacement::default();
    if want == 0 {
        return out;
    }
    let phys = *fauna.config().founder(founder);
    let founding = fauna.config().founding;
    // A flyer (F1) is founded perched near nectar; walkable components do not enter it.
    if phys.founding_site == cubarium_voxel_fauna::FoundingSite::NearNectar {
        let room = phys.adult_body().headroom_voxels(world.config().voxel_m);
        let reach = founder.manifest().cone_range_m;
        let pool_of = |stands_only: bool| -> Vec<Site> {
            let view = world.view();
            let fv = flora.view();
            let sources = if stands_only {
                nectar_stands(&view, &fv)
            } else {
                nectar_sources(&view, &fv)
            };
            sites
                .iter()
                .copied()
                .filter(|s| {
                    // Flyers can leave a perch in the next shower. The water that
                    // stood here during the completed pre-roll does not strand them,
                    // and a plant on the face is precisely the food they perch at.
                    !reserved.contains(s)
                        && near_ok(s)
                        && view.water_depth_m(i64::from(s.x), s.y, s.z) <= 0.0
                        && has_headroom(&view, i64::from(s.x), s.y, s.z, room)
                        // Its span fits on the face, with room to take off: a fifth of
                        // its band clear overhead.
                        && cubarium_voxel_fauna::flyer_fits_on_face(
                            &view,
                            &phys,
                            phys.core.body_max,
                            *s,
                            0.2 * phys.flight.map_or(0.0, |f| f.band_max_m),
                        )
                        && near_nectar(&view, &sources, *s, reach)
                })
                .collect()
        };
        // Near the flowers that feed first (a bloomcrown's nectar carries mineral; a
        // latticevine's does not, and flowers only after a shower); near any nectar
        // when no such face is left.
        let mut pool = pool_of(true);
        if pool.len() < want {
            let mut seen: FxHashSet<Site> = pool.iter().copied().collect();
            for s in pool_of(false) {
                if seen.insert(s) {
                    pool.push(s);
                }
            }
        }
        let sources = nectar_sources(&world.view(), &flora.view());
        sort_near_sources(&mut pool, world, &sources);
        let chosen = place(&pool, want, |_| Some(0), |_, _| true);
        out.chosen = chosen.len();
        for (k, site) in chosen.into_iter().enumerate() {
            match attempt(
                &mut out,
                world,
                fauna,
                founder,
                site,
                k,
                want,
                stores,
                max_attempts,
            ) {
                None => break,
                Some(false) => {}
                Some(true) => {
                    taken.push(site);
                    out.placed += 1;
                }
            }
        }
        return out;
    }
    // Every lineage left is founded as walking bodies on the ground: only where the
    // whole disc clears its headroom. Every component with enough food is a candidate;
    // a small dark grove can carry capgnawers even when the largest component is bright.
    // An aquatic body's graph wades any depth, so its water faces are in it.
    let graph = routes.graph(&phys, founding.clearance_margin_m);
    // LS-MESA: never on a component the adult reads as an island ([`RouteGraph::island`],
    // the square `RouteGraph::node_under` refuses): a body founded there is off its graph
    // from its first tick, with no way on and nowhere to drop. Seed 1 of the wide world
    // founded both loftstriders on a mesa 33 x 31 columns across (858 faces, past the
    // family's minimum region), its cliffs past their step all round, and they browsed it
    // for hours, shut in.
    let side = RouteGraph::island_side((phys.adult_body().footprint_radius() / world.config().voxel_m).ceil().max(0.0) as u32);
    let found: FxHashSet<Site> = graph
        .faces
        .iter()
        .enumerate()
        .filter(|&(i, _)| !graph.island(i, side))
        .map(|(_, f)| *f)
        .collect();
    // A glider (F3, the seedporter) is founded on the ground within its roost reach of
    // a fruit source (a fruiting stand past its seedling profile or a latticevine-
    // covered face): its food hangs in crowns and on walls, out of a walker's
    // components.
    if let Some(glider) = phys.glider {
        let room = phys.adult_body().headroom_voxels(world.config().voxel_m);
        let drown = phys.drown_depth_m(&phys.adult_body());
        let mut pool: Vec<Site> = {
            let view = world.view();
            let fv = flora.view();
            let sources = fruit_sources(&view, &fv);
            sites
                .iter()
                .copied()
                .enumerate()
                .filter(|(i, s)| {
                    !taken.contains(s)
                        && near_ok(s)
                        && wettest[*i] <= drown
                        && view.water_depth_m(i64::from(s.x), s.y, s.z) <= 0.0
                        && has_headroom(&view, i64::from(s.x), s.y, s.z, room)
                        && found.contains(s)
                        && near_nectar(&view, &sources, *s, glider.roost_search_m)
                })
                .map(|(_, s)| s)
                .collect()
        };
        sort_near_sources(
            &mut pool,
            world,
            &fruit_sources(&world.view(), &flora.view()),
        );
        let chosen = place(&pool, want, |_| Some(0), |_, _| true);
        out.chosen = chosen.len();
        for (k, site) in chosen.into_iter().enumerate() {
            match attempt(
                &mut out,
                world,
                fauna,
                founder,
                site,
                k,
                want,
                stores,
                max_attempts,
            ) {
                None => break,
                Some(false) => {}
                Some(true) => {
                    taken.push(site);
                    out.placed += 1;
                }
            }
        }
        return out;
    }
    let need = founding.accept_founder_hours * founding_upkeep_per_hour(&phys);
    let map = routes.map(&phys, founding.clearance_margin_m, &graph);
    // The food totals and source faces query exactly the same immutable layers.
    // Reuse reach results here, before this lineage can deposit litter or spawn larvae.
    let view = world.view();
    let fv = flora.view();
    let (reach, food) = {
        let _profile = cubarium_voxel::profile::founding::span("food_on");
        let reach = food_reach(&map, &view, &fv, phys.diet, compute_pool());
        let food = food_on_reach(&map, &fv, &phys, &reach);
        (reach, food)
    };
    let nearest = nearest_food_faces(&graph,
        &food_faces_reach(&map, &fv, phys.diet, &reach), world.config().seed);
    drop(reach);
    match phys.founding_site {
        // On litter-bearing soil: dry open soil away from the stands, each with its
        // own starter tile of leaf litter laid under it first, so the founder begins
        // on a cue it can smell and a stock it can bite. The starter tile is stock
        // too, and it is counted.
        cubarium_voxel_fauna::FoundingSite::LitterBed => {
            let room = phys.adult_body().headroom_voxels(world.config().voxel_m);
            let mut pool: Vec<Site> = {
                let view = world.view();
                sites
                    .iter()
                    .copied()
                    .enumerate()
                    .filter(|(i, s)| {
                        !taken.contains(s)
                            && near_ok(s)
                            && wettest[*i] <= phys.drown_depth_m(&phys.adult_body())
                            && view.material_at(i64::from(s.x), s.y, s.z) == Material::Soil
                            && view.water_depth_m(i64::from(s.x), s.y, s.z) <= 0.0
                            && has_headroom(&view, i64::from(s.x), s.y, s.z, room)
                            && found.contains(s)
                            && map
                                .component_of(*s)
                                .and_then(|c| food.get(&c))
                                .is_some_and(|f| f.producers > 0)
                    })
                    .map(|(_, s)| s)
                    .collect()
            };
            pool.sort_by_cached_key(|s| nearest.get(s).copied().unwrap_or((u32::MAX, 0)));
            let chosen = place(
                &pool,
                want,
                |s| map.component_of(s),
                |c, k| {
                    let stock = food.get(&c).map_or(0.0, |f| f.stock);
                    stock + k as f64 * founding.starter_litter_organic >= need * k as f64
                },
            );
            out.chosen = chosen.len();
            for (k, site) in chosen.into_iter().enumerate() {
                if out.attempted >= max_attempts {
                    break;
                }
                if !flora.deposit(
                    site,
                    Deposit {
                        kind: DepositKind::Litter,
                        organic: founding.starter_litter_organic,
                        mineral: founding.starter_litter_organic
                            * founding.starter_litter_mineral_fraction,
                        energy: founding.starter_litter_organic
                            * founding.starter_litter_energy_density,
                    },
                ) {
                    // No tile, no founder: an attempt that failed.
                    out.attempted += 1;
                    continue;
                }
                out.litter_tiles += 1;
                if attempt(
                    &mut out,
                    world,
                    fauna,
                    founder,
                    site,
                    k,
                    want,
                    stores,
                    max_attempts,
                ) == Some(true)
                {
                    taken.push(site);
                    out.placed += 1;
                }
            }
        }
        // **After the food**: a face with room for its body, water under its wade
        // depth, a stocked layer its mouth actually reaches from there, and somewhere
        // else to go when that patch is bare — a walkable route to a second stand.
        // There is no foodless fallback: a lineage with nowhere to live is a
        // shortfall in `Seeded` and nothing is placed (plan §5).
        cubarium_voxel_fauna::FoundingSite::AtFood => {
            let mut meadow: Vec<Site> = nearest.keys().copied().collect();
            meadow.sort_by_cached_key(|s| nearest[s]);
            // A body drowns in the stream's way as surely as a plant does: under its
            // own height of water it would be drowning (package mobility). An aquatic
            // body never drowns (roster R2b).
            if !phys.aquatic {
                let drown = phys.drown_depth_m(&phys.adult_body());
                // Each face's first index among `sites`, looked up rather than scanned for.
                let first = first_site_indices(sites);
                meadow.retain(|f| first.get(f).is_none_or(|&i| wettest[i] <= drown));
            }
            meadow.retain(|f| found.contains(f) && !reserved.contains(f) && near_ok(f));
            let (chosen, fallback) = place_at_food(&meadow, want, &graph, &phys, &food, need);
            out.region_fallback = fallback;
            if fallback {
                eprintln!(
                    "founding {}: no food-covering region meets {} walkable faces; using the largest food-covering region",
                    founder.name(), phys.founding_min_region_faces,
                );
            }
            out.chosen = chosen.len();
            for (k, site) in chosen.into_iter().enumerate() {
                match attempt(
                    &mut out,
                    world,
                    fauna,
                    founder,
                    site,
                    k,
                    want,
                    stores,
                    max_attempts,
                ) {
                    None => break,
                    Some(false) => {}
                    Some(true) => out.placed += 1,
                }
            }
        }
        cubarium_voxel_fauna::FoundingSite::NearNectar => unreachable!("founded above"),
    }
    out
}

/// The nectar-making stands' column centres alone ([`nectar_sources`] without the vines).
fn nectar_stands(view: &VoxelView<'_>, fv: &FloraView<'_>) -> Vec<(f64, f64)> {
    let v = view.config.voxel_m;
    fv.stands
        .iter()
        .filter(|s| s.profile_stage >= 1 && fv.config.species(s.species).nectar_per_s > 0.0)
        .map(|s| ((f64::from(s.site.x) + 0.5) * v, (f64::from(s.site.z) + 0.5) * v))
        .collect()
}

/// **Nectar sources** (F1): the column centres, metres, of every stand of a species that
/// makes nectar once past its seedling profile, and of every latticevine-covered face.
fn nectar_sources(view: &VoxelView<'_>, fv: &FloraView<'_>) -> Vec<(f64, f64)> {
    let v = view.config.voxel_m;
    let mut out: Vec<(f64, f64)> = fv
        .stands
        .iter()
        .filter(|s| s.profile_stage >= 1 && fv.config.species(s.species).nectar_per_s > 0.0)
        .map(|s| ((f64::from(s.site.x) + 0.5) * v, (f64::from(s.site.z) + 0.5) * v))
        .collect();
    out.extend(
        fv.cover
            .faces()
            .iter()
            .map(|c| ((f64::from(c.face.x) + 0.5) * v, (f64::from(c.face.z) + 0.5) * v)),
    );
    out
}

/// **Fruit sources** (F3): the column centres, metres, of every stand of a species that
/// hangs fruit once past its seedling profile (lanternberry), and of every
/// latticevine-covered face (its beads).
fn fruit_sources(view: &VoxelView<'_>, fv: &FloraView<'_>) -> Vec<(f64, f64)> {
    let v = view.config.voxel_m;
    let mut out: Vec<(f64, f64)> = fv
        .stands
        .iter()
        .filter(|s| s.profile_stage >= 1 && fv.config.species(s.species).fruit_per_s > 0.0)
        .map(|s| ((f64::from(s.site.x) + 0.5) * v, (f64::from(s.site.z) + 0.5) * v))
        .collect();
    out.extend(
        fv.cover
            .faces()
            .iter()
            .map(|c| ((f64::from(c.face.x) + 0.5) * v, (f64::from(c.face.z) + 0.5) * v)),
    );
    out
}

/// Whether the face `site`'s centre is within `reach` (horizontally, on the ring) of a
/// nectar (or fruit) source.
fn near_nectar(view: &VoxelView<'_>, sources: &[(f64, f64)], site: Site, reach: f64) -> bool {
    let v = view.config.voxel_m;
    let ring = f64::from(view.config.width) * v;
    let zring = view.config.wrap_m().z_m;
    let (x, z) = ((f64::from(site.x) + 0.5) * v, (f64::from(site.z) + 0.5) * v);
    sources.iter().any(|&(sx, sz)| {
        let dx = (x - sx).rem_euclid(ring);
        let dx = dx.min(ring - dx);
        (dx * dx + axis_gap(z, sz, zring).powi(2)).sqrt() <= reach
    })
}

/// Choose up to `want` faces from `pool` in its nearest-food order, taking a face
/// only while `fits(component, k)` says its
/// component can carry `k` founders with this one among them. A face on no component is
/// never taken.
fn place(
    pool: &[Site],
    want: usize,
    component: impl Fn(Site) -> Option<usize>,
    fits: impl Fn(usize, usize) -> bool,
) -> Vec<Site> {
    let mut chosen: Vec<Site> = Vec::new();
    let mut count: BTreeMap<usize, usize> = BTreeMap::new();
    for site in pool {
        if chosen.len() >= want {
            break;
        }
        if chosen.contains(site) {
            continue;
        }
        let Some(c) = component(*site) else {
            continue;
        };
        let k = count.get(&c).copied().unwrap_or(0) + 1;
        if fits(c, k) {
            count.insert(c, k);
            chosen.push(*site);
        }
    }
    chosen
}

/// Preserve the AtFood face order and spacing, optionally restricting it to one
/// family range. Region rank is the first eligible face's existing food/random rank.
fn place_at_food(
    pool: &[Site],
    want: usize,
    graph: &RouteGraph,
    phys: &FounderPhysiology,
    food: &BTreeMap<usize, ComponentFood>,
    need: f64,
) -> (Vec<Site>, bool) {
    // The food map's labels: the graph's component ids (`route_map_on_graph`).
    let component_of = |s: Site| graph.component_of(s).map(ComponentId::label);
    let fits = |c, k| covers(phys, food.get(&c).copied().unwrap_or_default(), need, k);
    let size = |site| graph.face(site).map_or(0, |i| graph.component_len(i));
    let minimum = phys.founding_min_region_faces as usize;
    if !phys.founding_together {
        let pool: Vec<_> = pool.iter().copied().filter(|&s| size(s) >= minimum).collect();
        return (place(&pool, want, component_of, fits), false);
    }

    // Visit components in face rank order. Food must carry the entire group before
    // any body is placed; the individual gate below remains unchanged.
    let mut seen = std::collections::HashSet::new();
    let mut selected = None;
    let mut largest = None;
    for &site in pool {
        let Some(c) = component_of(site) else { continue };
        if !seen.insert(c) || !fits(c, want) {
            continue;
        }
        let faces = size(site);
        if faces >= minimum {
            selected = Some(c);
            break;
        }
        if largest.is_none_or(|(_, n)| faces > n) {
            largest = Some((c, faces));
        }
    }
    let fallback = selected.is_none() && largest.is_some();
    let selected = selected.or(largest.map(|(c, _)| c));
    let pool: Vec<_> = pool.iter().copied()
        .filter(|&s| selected.is_some() && component_of(s) == selected)
        .collect();
    (place(&pool, want, component_of, fits), fallback)
}

/// A lineage's adult **basal upkeep per hour**, organic units:
/// `core.maintenance_per_s · core.body_max · 3600`. Basal maintenance only — no motor
/// respiration, no gestation — of a body at the size a founder grows into.
pub fn upkeep_per_hour(phys: &FounderPhysiology) -> f64 {
    phys.core.maintenance_per_s * phys.core.body_max * 3600.0
}

/// The upkeep the **founding gate** judges a lineage's stock against: a x1 body's,
/// [`upkeep_per_hour`] over the physiology's recorded `mass_scale` (1 shipped, where the
/// two are the same). A heavier body lives on regrowth rather than on what stands at the
/// start (audit round, `design/handoffs/voxel-audit-round-2026-09-28.md` §2), so the gate
/// puts its founders where a x1 body's would go and the run says whether they live.
pub fn founding_upkeep_per_hour(phys: &FounderPhysiology) -> f64 {
    upkeep_per_hour(phys) / phys.mass_scale
}

/// Whether a component's food carries `k` founders of a lineage at `need` each — the
/// founding gate and the acceptance verdict's one rule. A **film-eater** (roster R2b)
/// counts any film as food: seeded film is a thin living start that grows, so a
/// component holding film at all carries it.
fn covers(phys: &FounderPhysiology, f: ComponentFood, need: f64, k: usize) -> bool {
    if phys.diet.eats(cubarium_voxel_fauna::Food::Film) {
        return f.stock > 0.0;
    }
    f.stock >= need * k as f64
}

/// Each walkable component's food for a lineage, and the route map it was read on.
pub fn lineage_food(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    phys: &FounderPhysiology,
    founder: Founder,
) -> (RouteMap, BTreeMap<usize, ComponentFood>) {
    let _ = founder;
    let map = RouteMap::for_founder(view, phys);
    let food = food_on(&map, view, fv, phys);
    (map, food)
}

fn food_on_graph(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    phys: &FounderPhysiology,
    graph: &RouteGraph,
) -> (RouteMap, BTreeMap<usize, ComponentFood>) {
    let _profile = cubarium_voxel::profile::founding::span("food_on_graph");
    let map = route_map_on_graph(view, phys, graph);
    let food = food_on(&map, view, fv, phys);
    (map, food)
}

/// The founder's route map labelled by the body-clear walking graph's components: the
/// labelling the acceptance verdict's component indices refer to. Faces outside the
/// walking graph get a sentinel component that no founder can occupy.
pub fn judged_route_map(view: &VoxelView<'_>, phys: &FounderPhysiology, clearance_margin_m: f64) -> RouteMap {
    let _profile = cubarium_voxel::profile::founding::span("judged_route_map");
    route_map_on_graph(view, phys, &RouteGraph::for_founder(view, phys, clearance_margin_m))
}

/// Cache only geometry, on a world borrowed immutably for the cache's whole life.
/// Food and flooded eligibility are always read afresh by their callers.
#[derive(PartialEq, Eq)]
struct FoundingRouteKey {
    body_and_wade: [u64; 9],
    step: cubarium_voxel_fauna::StepLimits,
    climbs: bool,
    margin: u64,
}

struct FoundingRoutes<'a> {
    world: &'a World,
    l0: Option<cubarium_voxel_fauna::FoundingL0<'a>>,
    maps: Vec<(FoundingRouteKey, Arc<RouteMap>)>,
    graphs: Vec<(FoundingRouteKey, Arc<RouteGraph>)>,
}

impl<'a> FoundingRoutes<'a> {
    fn new(world: &'a World) -> Self {
        Self { world, l0: None, maps: Vec::new(), graphs: Vec::new() }
    }

    fn key(&self, phys: &FounderPhysiology, margin: f64) -> FoundingRouteKey {
        let body = phys.adult_body();
        // Exact float bits include signed zero. These are all the inputs used by
        // RouteMap::for_founder and RouteGraph::for_founder on this fixed world.
        FoundingRouteKey {
            body_and_wade: [body.length_m, body.width_m, body.height_m, body.eye_m,
                body.mouth_floor_m, body.mouth_ceiling_m, body.contact_m, body.mouth_reach_m,
                phys.wade_depth_m(&body)].map(f64::to_bits),
            step: phys.step_limits(self.world.config().voxel_m),
            climbs: phys.climbs_walls,
            margin: margin.to_bits(),
        }
    }

    fn graph(&mut self, phys: &FounderPhysiology, margin: f64) -> Arc<RouteGraph> {
        let key = self.key(phys, margin);
        if let Some((_, graph)) = self.graphs.iter().find(|(k, _)| *k == key) {
            return Arc::clone(graph);
        }
        let l0 = self.l0.get_or_insert_with(|| cubarium_voxel_fauna::FoundingL0::new(&self.world.view()));
        let graph = Arc::new(l0.for_founder(phys, margin));
        self.graphs.push((key, Arc::clone(&graph)));
        graph
    }

    fn map(&mut self, phys: &FounderPhysiology, margin: f64, graph: &RouteGraph) -> Arc<RouteMap> {
        let key = self.key(phys, margin);
        if let Some((_, map)) = self.maps.iter().find(|(k, _)| *k == key) {
            return Arc::clone(map);
        }
        let map = Arc::new(route_map_on_graph(&self.world.view(), phys, graph));
        self.maps.push((key, Arc::clone(&map)));
        map
    }
}

fn route_map_on_graph(view: &VoxelView<'_>, phys: &FounderPhysiology, graph: &RouteGraph) -> RouteMap {
    let _profile = cubarium_voxel::profile::founding::span("route_map_on_graph");
    // Mouth reach and body-clear walking must refer to the same components.
    RouteMap::for_founder_with_components(view, phys, |faces| {
        faces
            .iter()
            .map(|site| graph.component_of(*site).map(ComponentId::label).unwrap_or(usize::MAX))
            .collect()
    })
}

fn placement_rank(seed: u64, s: Site) -> u64 {
    crate::found::placement_seed(
        seed,
        (u64::from(s.x) << 40) ^ (u64::from(s.y) << 20) ^ u64::from(s.z),
    )
}

/// Multi-source BFS, on the live disc-clear graph, from every face whose mouth can
/// reach food. All stocked components participate; the largest has no special status.
fn nearest_food_faces(
    graph: &RouteGraph,
    sources: &[Site],
    seed: u64,
) -> std::collections::HashMap<Site, (u32, u64)> {
    let _profile = cubarium_voxel::profile::founding::span("nearest_food_faces");
    let mut distance = vec![u32::MAX; graph.faces.len()];
    let mut queue = std::collections::VecDeque::new();
    for &site in sources {
        if let Some(i) = graph.face(site) {
            if distance[i] == u32::MAX {
                distance[i] = 0;
                queue.push_back(i);
            }
        }
    }
    while let Some(i) = queue.pop_front() {
        // A one-step distance query's distance-1 nodes are exactly this row.
        // Only minimum distances are retained; neighbour visitation order cannot change them.
        for j in graph.neighbours(i) {
            if distance[j] == u32::MAX {
                distance[j] = distance[i] + 1;
                queue.push_back(j);
            }
        }
    }
    graph
        .faces
        .iter()
        .copied()
        .zip(distance)
        .filter(|(_, d)| *d != u32::MAX)
        .map(|(s, d)| (s, (d, placement_rank(seed, s))))
        .collect()
}

fn sort_near_sources(pool: &mut [Site], world: &World, sources: &[(f64, f64)]) {
    let _profile = cubarium_voxel::profile::founding::span("sort_near_sources");
    let v = world.config().voxel_m;
    let width = f64::from(world.config().width) * v;
    let zring = world.config().wrap_m().z_m;
    let distance = |s: Site| {
        sources
            .iter()
            .map(|&(x, z)| {
                let dx = ((f64::from(s.x) + 0.5) * v - x).abs();
                let dx = dx.min((width - dx).abs());
                let dz = axis_gap((f64::from(s.z) + 0.5) * v, z, zring);
                dx * dx + dz * dz
            })
            .fold(f64::INFINITY, f64::min)
    };
    // Evaluate the identical source fold once per face, rather than twice per
    // comparison. Stable sorting retains the input order even on rank collisions.
    let mut ranked: Vec<_> = pool.iter().map(|&s|
        (s, distance(s), placement_rank(world.config().seed, s))
    ).collect();
    ranked.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.2.cmp(&b.2)));
    for (site, (s, _, _)) in pool.iter_mut().zip(ranked) {
        *site = s;
    }
}

#[cfg(test)]
fn food_faces(
    map: &RouteMap,
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    diet: cubarium_voxel_fauna::Diet,
) -> Vec<Site> {
    let reach = food_reach(map, view, fv, diet, compute_pool());
    food_faces_reach(map, fv, diet, &reach)
}

/// A short-lived snapshot of pure mouth queries, shared only across immutable reads.
struct FoodReach {
    stands: Vec<Vec<(Vec<usize>, f64)>>,
    field: Vec<Vec<usize>>,
}

fn food_reach(
    map: &RouteMap, view: &VoxelView<'_>, fv: &FloraView<'_>, diet: cubarium_voxel_fauna::Diet,
    pool: Option<&TaskPool>,
) -> FoodReach {
    FoodReach {
        stands: ordered_ranges(fv.stands.len(), pool, |range| {
            fv.stands.range(range).map(|stand| {
                fv.layers(stand).into_iter().map(|layer|
                    (map.faces_reaching_layer(fv, view, stand, &layer, diet), layer.edible())
                ).collect()
            }).collect()
        }),
        field: ordered_map(&fv.field.sorted().collect::<Vec<_>>(), pool, |cell| map.faces_reaching_field(fv, view, cell, diet)),
    }
}

fn food_faces_reach(map: &RouteMap, fv: &FloraView<'_>, diet: cubarium_voxel_fauna::Diet, reach: &FoodReach) -> Vec<Site> {
    use cubarium_voxel_fauna::Food;
    let mut faces = Vec::new();
    for layers in &reach.stands {
        for (reached, _) in layers { faces.extend(reached.iter().map(|&i| map.faces[i])); }
    }
    for reached in &reach.field { faces.extend(reached.iter().map(|&i| map.faces[i])); }
    for g in fv.ground.iter() {
        if (diet.eats(Food::Litter) && g.litter > 0.0)
            || (diet.eats(Food::Carrion) && g.carrion > 0.0)
            || (diet.eats(Food::Film) && g.film > 0.0)
            || (diet.eats(Food::CapTissue) && fv.edible_ground_mycelium(g) > 0.0)
        {
            faces.extend(
                map.faces_reaching_pool(g.site)
                    .into_iter()
                    .map(|i| map.faces[i]),
            );
        }
    }
    // MYC-SWITCH: a standing troop's caps, reached at its site as a pool is.
    if diet.eats(Food::CapTissue) {
        for (net, t) in fv.troops() {
            if fv.edible_caps(net) > 0.0 {
                faces.extend(map.faces_reaching_pool(t.site).into_iter().map(|i| map.faces[i]));
            }
        }
    }
    faces.sort_unstable_by_key(|s| (s.y, s.x, s.z));
    faces.dedup();
    faces
}

/// One lineage's **reachability at founding** (training maps, 2026-10-08): how its
/// walkable land splits under its own route map ([`RouteMap::for_founder`], the same
/// standable faces, step rule and climbed walls the seeder and the acceptance check
/// use). A readout only; nothing here gates or moves anything.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reach {
    /// A flyer (founded near nectar): walkable components do not bound it, the rest is 0.
    pub flyer: bool,
    /// Standable faces of its adult body: its walkable land.
    pub faces: usize,
    /// Walkable components over those faces.
    pub components: usize,
    /// Faces in the largest component.
    pub largest_faces: usize,
    /// `largest_faces / faces` (0 with no land).
    pub largest_share: f64,
    /// Components holding food for it: any reached stock of its diet, or for a hunter
    /// any living body on its prey list.
    pub food_components: usize,
    /// Whether the largest component is one of those.
    pub largest_has_food: bool,
    /// Its living bodies (founders, at founding), and how many stand in the largest
    /// component.
    pub bodies: usize,
    pub bodies_in_largest: usize,
}

impl Reach {
    /// The `reach.tsv` header, matching [`Reach::tsv_row`].
    pub const TSV_HEADER: &'static str = "lineage\tflyer\tfaces\tcomponents\tlargest_faces\tlargest_share\tfood_components\tlargest_has_food\tbodies\tbodies_in_largest";

    /// One `reach.tsv` row.
    pub fn tsv_row(&self, founder: Founder) -> String {
        format!(
            "{}\t{}\t{}\t{}\t{}\t{:.4}\t{}\t{}\t{}\t{}",
            founder.name(),
            u8::from(self.flyer),
            self.faces,
            self.components,
            self.largest_faces,
            self.largest_share,
            self.food_components,
            u8::from(self.largest_has_food),
            self.bodies,
            self.bodies_in_largest
        )
    }
}

/// [`Reach`] for every lineage, in [`Founder::ALL`] order.
pub fn reachability(world: &World, flora: &Flora, fauna: &Fauna) -> [Reach; Founder::COUNT] {
    let view = world.view();
    let fv = flora.view();
    let av = fauna.view();
    Founder::ALL.map(|founder| {
        let phys = *fauna.config().founder(founder);
        let bodies: Vec<Site> = av
            .animals
            .iter()
            .filter(|a| a.founder == Some(founder))
            .map(|a| a.site)
            .collect();
        if phys.founding_site == cubarium_voxel_fauna::FoundingSite::NearNectar {
            return Reach { flyer: true, bodies: bodies.len(), ..Reach::default() };
        }
        let (map, food) = lineage_food(&view, &fv, &phys, founder);
        let mut size: BTreeMap<usize, usize> = BTreeMap::new();
        for &c in &map.components {
            *size.entry(c).or_default() += 1;
        }
        // The largest component; ties go to the lowest id, so the readout is stable.
        let largest = size
            .iter()
            .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
            .map(|(&c, &n)| (c, n));
        let fed: std::collections::BTreeSet<usize> = match phys.hunter {
            Some(h) => av
                .animals
                .iter()
                .filter(|a| a.founder.is_some_and(|f| h.hunts(f)))
                .filter_map(|a| map.component_of(a.site))
                .collect(),
            None => food
                .iter()
                .filter(|(_, f)| f.stock > 0.0)
                .map(|(&c, _)| c)
                .collect(),
        };
        let faces = map.faces.len();
        let largest_faces = largest.map_or(0, |(_, n)| n);
        Reach {
            flyer: false,
            faces,
            components: size.len(),
            largest_faces,
            largest_share: if faces == 0 { 0.0 } else { largest_faces as f64 / faces as f64 },
            food_components: fed.len(),
            largest_has_food: largest.is_some_and(|(c, _)| fed.contains(&c)),
            bodies: bodies.len(),
            bodies_in_largest: largest.map_or(0, |(c, _)| {
                bodies.iter().filter(|&&s| map.component_of(s) == Some(c)).count()
            }),
        }
    })
}

/// The food each component of `map` holds for a lineage's mouth, read off its
/// physiology's diet ([`cubarium_voxel_fauna::Diet`]) and founding site.
///
/// - **Stand foods** (foliage, cap tissue): the **edible** foliage
///   ([`cubarium_voxel_flora::StandLayer::edible`], above the grazing floor) of every
///   stand the diet accepts whose layers a mouth reaches from a face in the component
///   ([`RouteMap::faces_reaching_layer`], the tick's own band and per-layer scan with the
///   diet gate).
/// - **Pool foods** (litter, carrion): the pool a mouth reaches at a face's own height
///   ([`RouteMap::faces_reaching_pool`]).
/// - **Producers**: for an [`cubarium_voxel_fauna::FoundingSite::AtFood`] lineage every
///   stand it reaches is its own producer; for a
///   [`cubarium_voxel_fauna::FoundingSite::LitterBed`] lineage the living stands **rooted**
///   in the component that renew any of its food — a stand that sheds litter (when litter
///   is in the diet), or a stand whose tissue the diet accepts.
///
/// Each stock counts once per component however many faces reach it.
fn food_on(
    map: &RouteMap,
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    phys: &FounderPhysiology,
) -> BTreeMap<usize, ComponentFood> {
    food_on_pool(map, view, fv, phys, compute_pool())
}

fn food_on_pool(
    map: &RouteMap, view: &VoxelView<'_>, fv: &FloraView<'_>, phys: &FounderPhysiology,
    pool: Option<&TaskPool>,
) -> BTreeMap<usize, ComponentFood> {
    let _profile = cubarium_voxel::profile::founding::span("food_on");
    let reach = food_reach(map, view, fv, phys.diet, pool);
    food_on_reach(map, fv, phys, &reach)
}

fn food_on_reach(
    map: &RouteMap, fv: &FloraView<'_>, phys: &FounderPhysiology,
    reach: &FoodReach,
) -> BTreeMap<usize, ComponentFood> {
    use cubarium_voxel_fauna::{Food, FoundingSite};
    let diet = phys.diet;
    let reached_produce = phys.founding_site == FoundingSite::AtFood;
    let mut food: BTreeMap<usize, ComponentFood> = BTreeMap::new();
    // Add in the original stand/layer and sorted-component order. All queries
    // have completed; no floating-point reduction runs on workers.
    for (stand, layers) in fv.stands.iter().zip(&reach.stands) {
        let sc = fv.config.species(stand.species);
        if !(stand.foliage > 0.0) || !diet.accepts(sc.trophic) { continue; }
        let mut reached: std::collections::BTreeSet<usize> = Default::default();
        for (faces, edible) in layers {
            let comps: std::collections::BTreeSet<usize> = faces.iter().map(|&i| map.components[i]).collect();
            for c in comps {
                food.entry(c).or_default().stock += *edible;
                reached.insert(c);
            }
        }
        for c in reached {
            let f = food.entry(c).or_default();
            f.stands += 1;
            if reached_produce {
                f.producers += 1;
                f.production_per_h += sc.foliage_rate * stand.wood * 3600.0;
            }
        }
    }
    // The ground-cover field (GROUNDCOVER-3): each cell a mouth reaches is one stock of
    // its accepted covers' edible foliage, counted once per component, as a stand is.
    for (cell, faces) in fv.field.sorted().zip(&reach.field) {
        let accepted = |s: &&cubarium_voxel_flora::CoverStock| diet.accepts(fv.config.species(s.species).trophic);
        if !cell.stocks.iter().any(|s| accepted(&s) && s.foliage > 0.0) { continue; }
        let comps: std::collections::BTreeSet<usize> = faces.iter().map(|&i| map.components[i]).collect();
        if comps.is_empty() {
            continue;
        }
        let edible: f64 = cell
            .stocks
            .iter()
            .filter(accepted)
            .map(|s| cubarium_voxel_flora::stock_reach(fv.config, cell.site, cell.faces, s, None).0)
            .sum();
        let production: f64 = cell
            .stocks
            .iter()
            .filter(accepted)
            .map(|s| fv.config.species(s.species).foliage_rate * s.wood * 3600.0)
            .sum();
        for c in comps {
            let f = food.entry(c).or_default();
            f.stock += edible;
            f.stands += 1;
            if reached_produce {
                f.producers += 1;
                f.production_per_h += production;
            }
        }
    }
    let (litter, carrion) = (diet.eats(Food::Litter), diet.eats(Food::Carrion));
    if litter || carrion {
        for g in fv.ground.iter() {
            let amount = if litter { g.litter.max(0.0) } else { 0.0 }
                + if carrion { g.carrion.max(0.0) } else { 0.0 };
            if !(amount > 0.0) {
                continue;
            }
            let comps: std::collections::BTreeSet<usize> = map
                .faces_reaching_pool(g.site)
                .into_iter()
                .map(|i| map.components[i])
                .collect();
            for c in comps {
                food.entry(c).or_default().stock += amount;
            }
        }
    }
    // MYC-SWITCH: the glowcap is its mycelium on the ground, not a stand. A cap-tissue
    // diet's stock is the edible share of each face's mycelium and a standing troop's caps,
    // reached as a pool is (the mouth's own face); each network reached is one stand and
    // one producer of the component, its production what the reached mycelium fruits an
    // hour at full wetness (reported, not gated).
    if diet.eats(Food::CapTissue) {
        let fruit_per_h = fv.config.mycelium.fruit_per_s * 3600.0;
        let mut nets: std::collections::BTreeSet<(usize, u32)> = Default::default();
        for g in fv.ground.iter() {
            let edible = fv.edible_ground_mycelium(g);
            if !(edible > 0.0) {
                continue;
            }
            let comps: std::collections::BTreeSet<usize> = map
                .faces_reaching_pool(g.site)
                .into_iter()
                .map(|i| map.components[i])
                .collect();
            for c in comps {
                let f = food.entry(c).or_default();
                f.stock += edible;
                f.production_per_h += fruit_per_h * g.myc;
                if g.net != 0 {
                    nets.insert((c, g.net));
                }
            }
        }
        for (net, t) in fv.troops() {
            let caps = fv.edible_caps(net);
            if !(caps > 0.0) {
                continue;
            }
            let comps: std::collections::BTreeSet<usize> = map
                .faces_reaching_pool(t.site)
                .into_iter()
                .map(|i| map.components[i])
                .collect();
            for c in comps {
                food.entry(c).or_default().stock += caps;
                nets.insert((c, net));
            }
        }
        for (c, _) in nets {
            let f = food.entry(c).or_default();
            f.stands += 1;
            f.producers += 1;
        }
    }
    // Glassfilm (roster R2b): the film pool at a face's own height, every film site a
    // living patch of its own.
    if diet.eats(Food::Film) {
        for g in fv.ground.iter().filter(|g| g.film > 0.0) {
            let comps: std::collections::BTreeSet<usize> = map
                .faces_reaching_pool(g.site)
                .into_iter()
                .map(|i| map.components[i])
                .collect();
            for c in comps {
                let f = food.entry(c).or_default();
                f.stock += g.film;
                f.stands += 1;
                f.producers += 1;
            }
        }
    }
    if !reached_produce {
        for stand in fv.stands.iter() {
            let sc = fv.config.species(stand.species);
            let sheds = litter && sc.senescence > 0.0 && stand.foliage > 0.0;
            let tissue = diet.accepts(sc.trophic);
            if !(sheds || tissue) {
                continue;
            }
            let Some(c) = map.component_of(stand.site) else {
                continue;
            };
            let f = food.entry(c).or_default();
            f.producers += 1;
            f.production_per_h += sc.senescence * stand.foliage.max(0.0) * 3600.0;
        }
        // The field's cells likewise: a cell rooted in the component renews its food.
        for cell in fv.field.sorted() {
            let Some(c) = map.component_of(cell.site) else {
                continue;
            };
            for s in &cell.stocks {
                let sc = fv.config.species(s.species);
                let sheds = litter && sc.senescence > 0.0 && s.foliage > 0.0;
                if !(sheds || diet.accepts(sc.trophic)) {
                    continue;
                }
                let f = food.entry(c).or_default();
                f.producers += 1;
                f.production_per_h += sc.senescence * s.foliage.max(0.0) * 3600.0;
            }
        }
    }
    food
}

/// **The acceptance check** (decisions §8), read off the world as it stands: for each
/// lineage, the components its living founders stand in, each component's reachable
/// edible stock against `N · founders · upkeep`, and (shredder) a living producer rooted
/// in it. A world is accepted when every lineage has placed `wanted` founders, all of
/// them in habitable components.
pub fn accept(
    world: &World,
    flora: &Flora,
    fauna: &Fauna,
    wanted: [usize; Founder::COUNT],
) -> Acceptance {
    let mut routes = FoundingRoutes::new(world);
    accept_cached(world, flora, fauna, wanted, &mut routes)
}

fn accept_cached(
    world: &World,
    flora: &Flora,
    fauna: &Fauna,
    wanted: [usize; Founder::COUNT],
    routes: &mut FoundingRoutes<'_>,
) -> Acceptance {
    let _profile = cubarium_voxel::profile::founding::span("accept");
    let view = world.view();
    let fv = flora.view();
    let av = fauna.view();
    let mut out = Acceptance::default();
    for founder in Founder::ALL {
        let phys = *fauna.config().founder(founder);
        // COLONY C3: a lineage founded per host (the tree-guard colony) is placed on its hosts
        // and lives on their larvae, not on a walkable component's stock: no verdict to fail.
        // RS-ARRIVAL: likewise a pair founded at its own nest site ([`founded_at_nest_site`]).
        if phys.founding == cubarium_voxel_fauna::Founding::PerHost || founded_at_nest_site(founder) {
            out.lineages[founder.index()] = LineageVerdict {
                placed: av.animals.iter().filter(|a| a.founder == Some(founder)).count(),
                accepted: true,
                ratio: f64::INFINITY,
                ..LineageVerdict::default()
            };
            continue;
        }
        if wanted[founder.index()] == 0 && !av.animals.iter().any(|a| a.founder == Some(founder)) {
            out.lineages[founder.index()] = LineageVerdict {
                accepted: true,
                ratio: f64::INFINITY,
                ..LineageVerdict::default()
            };
            continue;
        }
        // A flyer (F1): one verdict over the world, each placed body within its fan's
        // range of a nectar source; the food is the sources' nectar now and per hour. A
        // glider (F3) likewise over fruit, within its roost reach of a fruit source.
        let product = if phys.founding_site == cubarium_voxel_fauna::FoundingSite::NearNectar {
            Some((
                nectar_sources(&view, &fv),
                founder.manifest().cone_range_m,
                fv.stands.iter().map(|s| s.nectar).sum::<f64>()
                    + fv.cover.faces().iter().map(|c| c.nectar).sum::<f64>(),
                fv.stands
                    .iter()
                    .filter(|s| s.profile_stage >= 1)
                    .map(|s| fv.config.species(s.species).nectar_per_s * 3600.0)
                    .sum::<f64>(),
            ))
        } else {
            phys.glider.map(|g| {
                (
                    fruit_sources(&view, &fv),
                    g.roost_search_m,
                    fv.stands.iter().map(|s| s.fruit).sum::<f64>()
                        + fv.cover.faces().iter().map(|c| c.fruit).sum::<f64>(),
                    fv.stands
                        .iter()
                        .filter(|s| s.profile_stage >= 1)
                        .map(|s| fv.config.species(s.species).fruit_per_s * 3600.0)
                        .sum::<f64>(),
                )
            })
        };
        if let Some((sources, reach, stock, production_per_h)) = product {
            let u = founding_upkeep_per_hour(&phys);
            let mut v = LineageVerdict {
                wanted: wanted[founder.index()],
                upkeep_per_h: u,
                accept_hours: fauna.config().founding.accept_founder_hours,
                ..LineageVerdict::default()
            };
            let mut near = 0usize;
            for a in av.animals.iter().filter(|a| a.founder == Some(founder)) {
                v.placed += 1;
                if near_nectar(&view, &sources, a.site, reach) {
                    near += 1;
                } else {
                    v.stranded += 1;
                }
            }
            let food = ComponentFood {
                stock,
                stands: sources.len(),
                producers: sources.len(),
                production_per_h,
            };
            if near > 0 {
                v.components.push(ComponentVerdict {
                    component: 0,
                    founders: near,
                    food,
                    habitable: !sources.is_empty(),
                });
            }
            v.accepted =
                v.placed >= v.wanted && v.stranded == 0 && v.components.iter().all(|c| c.habitable);
            v.ratio = if v.wanted == 0 {
                f64::INFINITY
            } else if v.placed == 0 || v.stranded > 0 || !(u > 0.0) {
                0.0
            } else {
                food.production_per_h / (u * v.placed as f64)
                    * (v.placed.min(v.wanted) as f64 / v.wanted as f64)
            };
            out.lineages[founder.index()] = v;
            continue;
        }
        let u = founding_upkeep_per_hour(&phys);
        // A carnivore arrives from its egg bank, not as a placed body: the seeder places
        // none of it and the verdict asks for none (its count is the bank's clutches).
        // A pack lineage (R3) is counted in packs: the verdict asks for their adults, and
        // its food is its prey's bodies — a component is habitable while something it
        // hunts stands in it (carrion, its diet, is nowhere at founding).
        let pack = phys.founding == cubarium_voxel_fauna::Founding::Pack;
        let wanted_bodies = match phys.founding {
            // A colony is founded per host (COLONY C3), never as a placed body.
            cubarium_voxel_fauna::Founding::Clutches | cubarium_voxel_fauna::Founding::PerHost | cubarium_voxel_fauna::Founding::Pods => 0,
            cubarium_voxel_fauna::Founding::Pack => {
                wanted[founder.index()] * phys.pack.map_or(0, |t| t.pack_size)
            }
            cubarium_voxel_fauna::Founding::Bodies => wanted[founder.index()],
        };
        let accept_hours = fauna.config().founding.accept_founder_hours;
        let mut v = LineageVerdict {
            wanted: wanted_bodies,
            upkeep_per_h: u,
            accept_hours,
            needs_producer: phys.founding_site == cubarium_voxel_fauna::FoundingSite::LitterBed,
            ..LineageVerdict::default()
        };
        if !av.animals.iter().any(|a| a.founder == Some(founder)) {
            v.accepted = v.wanted == 0;
            v.ratio = if v.wanted == 0 { f64::INFINITY } else { 0.0 };
            out.lineages[founder.index()] = v;
            continue;
        }
        let graph = routes.graph(&phys, fauna.config().founding.clearance_margin_m);
        let map = routes.map(&phys, fauna.config().founding.clearance_margin_m, &graph);
        let food = food_on(&map, &view, &fv, &phys);
        let prey_here: std::collections::BTreeSet<usize> = match (pack, phys.hunter) {
            (true, Some(h)) => av
                .animals
                .iter()
                .filter(|a| a.founder.is_some_and(|f| h.hunts(f)))
                .filter_map(|a| map.component_of(a.site))
                .collect(),
            _ => Default::default(),
        };
        let mut count: BTreeMap<usize, usize> = BTreeMap::new();
        for a in av.animals.iter().filter(|a| a.founder == Some(founder)) {
            v.placed += 1;
            match map.component_of(a.site) {
                Some(c) => *count.entry(c).or_default() += 1,
                None => v.stranded += 1,
            }
        }
        let mut worst = f64::INFINITY;
        for (c, n) in count {
            let f = food.get(&c).copied().unwrap_or_default();
            let habitable = if pack {
                prey_here.contains(&c)
            } else {
                covers(&phys, f, accept_hours * u, n) && (!v.needs_producer || f.producers > 0)
            };
            worst = worst.min(if pack {
                if habitable { f64::INFINITY } else { 0.0 }
            } else if u > 0.0 {
                f.stock / (u * n as f64)
            } else {
                f64::INFINITY
            });
            v.components.push(ComponentVerdict {
                component: c,
                founders: n,
                food: f,
                habitable,
            });
        }
        if v.stranded > 0 {
            worst = 0.0;
        }
        v.accepted =
            v.placed >= v.wanted && v.stranded == 0 && v.components.iter().all(|c| c.habitable);
        v.ratio = if v.wanted == 0 {
            f64::INFINITY
        } else if v.placed == 0 {
            0.0
        } else {
            worst * (v.placed.min(v.wanted) as f64 / v.wanted as f64)
        };
        out.lineages[founder.index()] = v;
    }
    out.accepted = out.lineages.iter().all(|l| l.accepted);
    out
}

/// Register each lineage's own observation-only heuristic as its birth factory: every
/// founder **born** in this layer is driven by one of these unless a caller replaces
/// them. Introduced bodies get theirs from [`introduce_founder`], out of the same
/// recipes.
pub fn install_heuristics(fauna: &mut Fauna) {
    // The reflexes run on the layer's own numbers ([`cubarium_voxel_fauna::TeacherConfig`]),
    // each lineage's from its one constructor ([`cubarium_voxel_fauna::heuristic`]).
    let cfg = fauna.config().teachers;
    for founder in Founder::ALL {
        fauna.set_founder_factory(
            founder,
            Arc::new(move || -> Box<dyn Controller> { cubarium_voxel_fauna::heuristic(founder, cfg) }),
        );
    }
}

/// The **prey components** of a carnivore lineage (§2.9): the walkable components of its
/// own route map that hold at least one living body on its prey list, each with the prey
/// faces in it, in route-map order — and the route map itself. Empty when the lineage
/// hunts nothing or no prey body stands anywhere it could walk.
pub(crate) fn prey_components(
    world: &World,
    fauna: &Fauna,
    hunter: Founder,
) -> (RouteMap, BTreeMap<usize, Vec<Site>>) {
    let phys = *fauna.config().founder(hunter);
    let map = RouteMap::for_founder(&world.view(), &phys);
    let mut out: BTreeMap<usize, Vec<Site>> = BTreeMap::new();
    let Some(h) = phys.hunter else {
        return (map, out);
    };
    for a in fauna.view().animals {
        let Some(f) = a.founder else { continue };
        if !h.hunts(f) {
            continue;
        }
        if let Some(c) = map.component_of(a.site) {
            out.entry(c).or_default().push(a.site);
        }
    }
    (map, out)
}

/// **The introduction control** (`design/predation-and-flight-2026-09-28.md` §2.9, the
/// `--introduce lanternjaw:N` flag and its viewer twin): `n` adult lanternjaws, each on a
/// standable face of a **prey component**, spread over those faces, arriving **hungry**
/// — full structure, the reserve at the wake line (`wake_at`, 0.5 of the cap), awake — so
/// a development introduction shows hunting at once rather than a satiated rest,
/// with the lineage's controller installed when a factory is registered. The ids placed,
/// or why none could be: nothing is placed where no prey lives.
pub fn introduce_lanternjaws(
    world: &World,
    flora: &Flora,
    fauna: &mut Fauna,
    n: usize,
) -> Result<Vec<u64>, String> {
    let _ = flora;
    let (map, prey) = prey_components(world, fauna, Founder::Lanternjaw);
    if prey.is_empty() {
        return Err(
            "no prey component: no frondgrazer or littershredder stands anywhere a              lanternjaw could walk, so none is introduced"
                .to_string(),
        );
    }
    let faces: Vec<Site> = map
        .faces
        .iter()
        .zip(&map.components)
        .filter(|(_, c)| prey.contains_key(c))
        .map(|(f, _)| *f)
        .collect();
    // The minimal gut: a founder arrives with its stomach at `s0 K` and wants food at
    // once, so an introduction shows a hunt soon at the ordinary arrival stores (the
    // satiated rest's wake line, which this used to arrive at, is gone).
    let stores = StartingStores {
        body: fauna.config().founding.arrival_body,
        reserve: fauna.config().founding.arrival_reserve,
    };
    let mut ids = Vec::new();
    for (k, site) in strided(&faces, n).into_iter().enumerate() {
        if fauna.apply(
            world,
            FaunaCommand::IntroduceFounderOnFace {
                site,
                founder: Founder::Lanternjaw,
                stores,
                heading_rad: spread_heading(k, n),
            },
        ) {
            let id = fauna.view().ledger.births - 1;
            fauna.install_founder_controller(id, Founder::Lanternjaw);
            ids.push(id);
        }
    }
    if ids.is_empty() {
        return Err("the prey components had no face a lanternjaw fits on".to_string());
    }
    Ok(ids)
}

/// Introduce up to `n` bonded groups of the lineage, with the configured founding group
/// size, on dry dens within reach of prey. Returns the founding members' lowest ids.
pub fn introduce_packs(
    world: &World,
    flora: &Flora,
    fauna: &mut Fauna,
    founder: Founder,
    n: usize,
) -> Result<Vec<u64>, String> {
    // The minimal gut: adults arrive wanting food (a stomach at `s0 K`), so a hunt shows
    // soon at the ordinary arrival stores.
    let stores = StartingStores {
        body: fauna.config().founding.arrival_body,
        reserve: fauna.config().founding.arrival_reserve,
    };
    found_packs(world, flora, fauna, founder, n, stores, None)
}

/// Seed as many damp leafy hosts as the head budget will stock with cohorts.
fn arrive_rimlings(world: &World, flora: &Flora, fauna: &mut Fauna, heads: usize) -> usize {
    let cfg = fauna.config().founding.arrival;
    let per_host = (cfg.rimling_eggs_per_host as usize + cfg.rimling_young_per_host as usize).max(1);
    let hosts = heads.div_ceil(per_host).min(u32::MAX as usize) as u32;
    let placed = fauna.found_rimlings(world, flora, &cubarium_voxel_fauna::pods::RimlingFounding {
        near: None,
        require_damp_soil: true,
        head_limit: heads,
        egg_cells: hosts,
        eggs_per_cell: cfg.rimling_eggs_per_host,
        young_hosts: hosts,
        young_per_host: f64::from(cfg.rimling_young_per_host),
        pods: 0,
        heads_per_pod: 0,
    });
    placed.eggs as usize + placed.young as usize
}

/// **A lineage's group arrives** (arrival by capacity, [`crate::arrival`]): `units` of it
/// (bodies, packs or clutches) placed as the founding places them — bodies by the
/// lineage's founding site rule on the support faces with the water standing now, packs of
/// the table's `arrival_size` adults on covered dens (the Veilhound's mated pair), an egg
/// bank among its prey — arriving as founders do
/// ([`founder_arrival`]) and fed ([`FoundingConfig::arrival_stomach`]). A family founded
/// together is recorded as one, and a larva lineage's founding cohorts go on its hosts.
/// Faces holding a stand or a body are kept clear as the founding keeps its plant founders'.
/// The bodies placed (eggs, for an egg bank); 0 when the world had nowhere for them.
///
/// [`FoundingConfig::arrival_stomach`]: cubarium_voxel_fauna::FoundingConfig::arrival_stomach
pub fn arrive(world: &World, flora: &mut Flora, fauna: &mut Fauna, founder: Founder, units: usize) -> usize {
    arrive_near(world, flora, fauna, founder, units, &[]).0
}

/// **[`arrive`], near saved places** (a re-founded save, [`crate::refound`]): a body-founded
/// lineage's bodies are first placed by its own site rule on only the support faces within
/// [`crate::refound::NEAR_M`] of any point of `near` (metres, `[x, y, z]`, the face's top
/// centre measured, `x` and a torus's `z` the short way round); the bodies that pool cannot
/// take are then placed as [`arrive`] places them, over the whole world, off the faces the
/// first pass took. Packs, egg banks, rimlings and the skewgaze keep their own site rules and
/// ignore `near`. `(placed, elsewhere)`: every body placed, and how many of them the second
/// pass placed. With `near` empty this is [`arrive`] exactly, and `elsewhere` is 0.
pub fn arrive_near(
    world: &World,
    flora: &mut Flora,
    fauna: &mut Fauna,
    founder: Founder,
    units: usize,
    near: &[[f64; 3]],
) -> (usize, usize) {
    use cubarium_voxel_fauna::Founding;
    if units == 0 {
        return (0, 0);
    }
    let phys = *fauna.config().founder(founder);
    // `ledger.births` is the id allocator (every body created takes it as its id, then it
    // rises; ids are never reused and a load refuses a save that breaks this), so the bodies
    // this call placed are exactly the lineage's living ids at or above its value now.
    let births_before = fauna.view().ledger.births;
    let mut elsewhere = 0;
    let placed = match phys.founding {
        // VH-PAIR: each arriving group is the table's `arrival_size` adults (the Veilhound's
        // mated pair), not the founding `pack_size`.
        Founding::Pack => {
            let stores = founder_arrival(&fauna.config().founding);
            let size = phys.pack.map(|k| k.arrival_bodies());
            let _ = found_packs(world, flora, fauna, founder, units, stores, size);
            fauna.view().animals.iter().filter(|a| a.founder == Some(founder) && a.id >= births_before).count()
        }
        Founding::Clutches => bury_founding_clutches(world, flora, fauna, founder, units).unwrap_or(0),
        Founding::Pods => return (arrive_rimlings(world, flora, fauna, units), 0),
        Founding::PerHost => 0,
        Founding::Bodies if founder == Founder::Skewgaze => {
            if units < 2 {
                return (0, 0);
            }
            let Some(nest) = cubarium_voxel_fauna::skewgaze::arrival_site(fauna, world, flora) else { return (0, 0) };
            cubarium_voxel_fauna::skewgaze::found_pair(fauna, world, flora, nest.point[0], nest.point[2]).map_or(0, |pair| pair.len())
        }
        Founding::Bodies => {
            let sites = support_sites(world);
            let wettest: Vec<f64> = {
                let view = world.view();
                sites.iter().map(|s| view.water_depth_m(i64::from(s.x), s.y, s.z)).collect()
            };
            let mut taken: Vec<Site> = flora.view().stands.iter().map(|s| s.site).collect();
            taken.extend(fauna.view().animals.iter().map(|a| a.site));
            taken.sort_unstable();
            taken.dedup();
            let stores = vec![founder_arrival(&fauna.config().founding); units];
            let mut ids;
            let mut placed = 0;
            let mut rest = &stores[..];
            if !near.is_empty() {
                let pool = near_faces(world, near, crate::refound::NEAR_M);
                let mut routes = FoundingRoutes::new(world);
                let mut occupied = TakenSites::from(std::mem::take(&mut taken));
                let first = place_bodies_reserved(world, flora, fauna, founder, &stores, &sites, &wettest,
                    &mut occupied, usize::MAX, &mut routes, &FxHashSet::default(), Some(&pool));
                taken = occupied.ordered;
                placed += first.placed;
                rest = &stores[first.placed.min(stores.len())..];
                // The faces the first pass took stay clear for the rest (the at-food rule does
                // not read `taken`).
                let v = fauna.view();
                let mine: FxHashSet<Site> = first.ids.iter().filter_map(|&id| v.animal(id).map(|a| a.site)).collect();
                ids = first.ids;
                if !rest.is_empty() {
                    let mut routes = FoundingRoutes::new(world);
                    let mut occupied = TakenSites::from(std::mem::take(&mut taken));
                    let second = place_bodies_reserved(world, flora, fauna, founder, rest, &sites, &wettest,
                        &mut occupied, usize::MAX, &mut routes, &mine, None);
                    placed += second.placed;
                    elsewhere = second.placed;
                    ids.extend(second.ids);
                }
            } else {
                let out = place_bodies(world, flora, fauna, founder, rest, &sites, &wettest, &mut taken, usize::MAX);
                placed = out.placed;
                ids = out.ids;
            }
            if phys.founding_together && !ids.is_empty() {
                fauna.record_founding_family(&ids, ids[0]);
            }
            if phys.larva.is_some() && placed > 0 {
                let _ = fauna.found_larvae(world, flora, founder);
            }
            placed
        }
    };
    let share = fauna.config().founding.arrival_stomach;
    let ids: Vec<u64> = fauna.view().animals.iter().filter(|a| a.founder == Some(founder) && a.id >= births_before).map(|a| a.id).collect();
    for id in ids {
        fauna.set_arrival_stomach(id, share);
    }
    (placed, elsewhere)
}

/// Every support face whose top centre is within `radius_m` of any of `points` (metres, `x`
/// and a torus's `z` measured the short way round). Columns are visited round each point, not
/// the whole world.
pub(crate) fn near_faces(world: &World, points: &[[f64; 3]], radius_m: f64) -> FxHashSet<Site> {
    let view = world.view();
    let c = world.config();
    let v = c.voxel_m;
    let (wrap, wm) = (c.wrap(), c.wrap_m());
    let short = |d: f64, period: f64| if period > 0.0 { let d = d.rem_euclid(period); d.min(period - d) } else { d.abs() };
    let reach = (radius_m / v).ceil() as i64 + 1;
    let mut seen_points: FxHashSet<[u64; 3]> = FxHashSet::default();
    let mut out = FxHashSet::default();
    for p in points {
        if !p.iter().all(|x| x.is_finite()) || !seen_points.insert(p.map(f64::to_bits)) {
            continue;
        }
        let (cx, cz) = ((p[0] / v).floor() as i64, (p[2] / v).floor() as i64);
        for dz in -reach..=reach {
            let Some(z) = wrap.z(cz + dz) else { continue };
            for dx in -reach..=reach {
                let x = (cx + dx).rem_euclid(i64::from(c.width.max(1)));
                for y in view.supports_in_column(x, z) {
                    let s = Site { x: x as u32, y, z };
                    let ddx = short((f64::from(s.x) + 0.5) * v - p[0], wm.x_m);
                    let ddz = short((f64::from(s.z) + 0.5) * v - p[2], wm.z_m);
                    let ddy = f64::from(s.y + 1) * v - p[1];
                    if (ddx * ddx + ddy * ddy + ddz * ddz).sqrt() <= radius_m {
                        out.insert(s);
                    }
                }
            }
        }
    }
    out
}

/// [`introduce_packs`] with every pack `size` adults instead of the table's `pack_size`
/// (a constructed start's pack sized to its prey, `design/handoffs/assembly-step1-2026-10-03.md`).
pub fn introduce_packs_sized(
    world: &World,
    flora: &Flora,
    fauna: &mut Fauna,
    founder: Founder,
    n: usize,
    size: usize,
) -> Result<Vec<u64>, String> {
    let stores = founder_arrival(&fauna.config().founding);
    found_packs(world, flora, fauna, founder, n, stores, Some(size))
}

/// [`introduce_packs`]'s placement with the given arrival stores. The founding points are
/// spread over the dry standable faces of the lineage's **prey components** (as the
/// lanternjaw's introduction places adults); for each pack the breeder takes the first
/// point (in that spread, from the pack's own offset) whose search finds a covered den and
/// whose den clears the spacing from each remembered den and lies off freshly marked ground
/// ([`cubarium_voxel_fauna::Fauna::fresh_markers_at`]). With no covered den anywhere,
/// the first spaced point's fallback (Fable): the face within `den_search_m` with the most
/// solid over it, else the founding point.
///
/// A den is a face of the route graph's founding component
/// ([`cubarium_voxel_fauna::founding_faces`], PIT: where the pack can come and go, never a
/// covered pocket it cannot stand in). The adults are founded on the den when it is in the
/// founding point's walking component, and otherwise on that component's face nearest the
/// den itself on its range's walking component; a dry cave or hall beats an overhang,
/// and any roof beats open ground. Terrain darkness and sky visibility break shelter ties.
fn found_packs(
    world: &World,
    flora: &Flora,
    fauna: &mut Fauna,
    founder: Founder,
    n: usize,
    stores: StartingStores,
    size: Option<usize>,
) -> Result<Vec<u64>, String> {
    let phys = *fauna.config().founder(founder);
    let Some(t) = phys.pack else {
        return Err(format!("the {} lineage has no pack table", founder.name()));
    };
    let spacing = phys.social.ok_or_else(|| format!("the {} lineage has no social table", founder.name()))?
        .found_den_spacing_m;
    if n == 0 {
        return Ok(Vec::new());
    }
    let (map, prey) = prey_components(world, fauna, founder);
    if prey.is_empty() {
        return Err(format!(
            "no prey component: nothing a {} hunts stands anywhere it could walk",
            founder.name()
        ));
    }
    let view = world.view();
    let v = view.config.voxel_m;
    let ring = f64::from(view.config.width) * v;
    // A face its body can stand on and walk off: dry, and its footprint disc's columns
    // all clear over it for the body's height. (A standable face checks only its own
    // column; a disc straddling a low roof beside it is refused every step, which would
    // found a pack it can never leave.)
    let body = phys.adult_body();
    let room = body.headroom_voxels(v);
    let reach = ((body.footprint_radius() - 0.5 * v) / v).ceil().max(0.0) as i64;
    let wet = |s: &Site| view.water_depth_m(i64::from(s.x), s.y, s.z) > 0.0;
    let dry = |s: &Site| {
        !wet(s)
            && (-reach..=reach).all(|dx| {
                (-reach..=reach).all(|dz| {
                    // Across a torus's seam; past a ring's walls nothing roofs it.
                    view.config.wrap().z(i64::from(s.z) + dz).is_none_or(|z| has_headroom(&view, i64::from(s.x) + dx, s.y, z, room))
                })
            })
    };
    // A pack walks: only where the whole disc clears its headroom, in the largest
    // walkable component (fix 2, `design/handoffs/browser-stuck-in-crags-2026-10-01.md`).
    let found: std::collections::HashSet<Site> =
        cubarium_voxel_fauna::founding_faces(&view, &phys, fauna.config().founding.clearance_margin_m)
            .into_iter()
            .collect();
    let faces: Vec<(Site, usize)> = map
        .faces
        .iter()
        .zip(&map.components)
        .filter(|(f, c)| prey.contains_key(c) && dry(f) && found.contains(*f))
        .map(|(f, c)| (*f, *c))
        .collect();
    if faces.is_empty() {
        return Err("the prey components have no dry face it fits on".to_string());
    }
    // Den spacing and the den search read a distance (round the ring in x, and across a
    // torus's seam in z), never an x interval.
    let zring = view.config.wrap_m().z_m;
    let dist = |a: Site, b: Site| {
        let (ax, az) = cubarium_voxel_fauna::pack_centre(a, v);
        let (bx, bz) = cubarium_voxel_fauna::pack_centre(b, v);
        let dx = (bx - ax).rem_euclid(ring);
        let dx = dx.min(ring - dx);
        (dx * dx + axis_gap(bz, az, zring).powi(2)).sqrt()
    };
    // A den must itself be on the range's walking component, with a dry footprint.
    // Rank its actual shelter, rather than roof thickness or proximity to an arbitrary
    // founding point: a dark hall beats a bright overhang, and either beats open ground.
    let glowcap = flora.config().species(Species::Glowcap);
    let all: Vec<(Site, usize)> = map.faces.iter().zip(&map.components)
        .filter(|(f, _)| dry(f) && found.contains(*f))
        .map(|(f, c)| (*f, *c)).collect();
    let qualities: std::cell::RefCell<FxHashMap<Site, cubarium_voxel_fauna::DenQuality>> =
        std::cell::RefCell::new(FxHashMap::default());
    let quality = |s: Site| -> cubarium_voxel_fauna::DenQuality {
        if let Some(&q) = qualities.borrow().get(&s) {
            return q;
        }
        let q = cubarium_voxel_fauna::den_quality(&view, glowcap, s, &t);
        qualities.borrow_mut().insert(s, q);
        q
    };
    let mut dens: FxHashSet<Site> = fauna.animals().iter()
        .filter(|a| a.founder == Some(Founder::Chorister))
        .filter_map(|a| fauna.den_of(a.id))
        .collect();
    let points = strided(&faces, (16 * n).min(faces.len()));
    let mut ids = Vec::new();
    for k in 0..n {
        // Spaced from every remembered den, and off freshly marked ground (BONDS stage 1, the
        // bond plan §2 "Founding": a new group knows no one, so any fresh mark is a stranger's).
        let spaced = |s: Site| {
            dens.iter().all(|&d| d != s && dist(d, s) >= spacing) && fauna.fresh_markers_at(founder, s, &view).is_empty()
        };
        let offset = (k * points.len()) / n;
        let mut chosen: Option<Site> = None;
        for j in 0..points.len() {
            let point = points[(offset + j) % points.len()];
            if !spaced(point.0) { continue; }
            let candidate = all.iter()
                .filter(|(f, c)| *c == point.1 && spaced(*f) && dist(*f, point.0) <= t.den_search_m)
                .min_by(|a, b| quality(a.0).compare(quality(b.0))
                    .then(dist(a.0, point.0).total_cmp(&dist(b.0, point.0)))
                    .then(a.0.cmp(&b.0)))
                .map(|d| d.0);
            if let Some(den) = candidate
                && chosen.is_none_or(|old| quality(den).compare(quality(old)).is_lt())
            {
                chosen = Some(den);
            }
        }
        let Some(den) = chosen else { break; };
        let Ok(members) = found_group_at(world, fauna, founder, den, stores, size, spread_heading(k, n)) else { continue; };
        dens.insert(den);
        ids.push(members[0]);
    }
    if ids.is_empty() {
        return Err(format!(
            "no den for a {} pack: no dry face of a prey component {} m from every standing den and off fresh marks",
            founder.name(),
            spacing
        ));
    }
    Ok(ids)
}

/// Local den fit only. Route membership and prey are background expectations.
pub fn check_den_site(world: &World, fauna: &Fauna, founder: Founder, den: Site) -> Result<(), String> {
    let c = world.config();
    if den.x >= c.width || den.y >= c.height || c.wrap().z(i64::from(den.z)) != Some(den.z) { return Err("den is outside the world".into()); }
    let phys = fauna.config().founder(founder);
    if phys.social.is_none() { return Err("this lineage has no social table".into()); }
    fauna.check_spot(world, founder, phys.core.birth_body, cubarium_voxel_fauna::Spot::Face(den))?;
    let body = phys.adult_body();
    let room = body.headroom_voxels(c.voxel_m);
    let reach = ((body.footprint_radius() - 0.5*c.voxel_m)/c.voxel_m).ceil().max(0.0) as i64;
    let view = world.view();
    for dx in -reach..=reach { for dz in -reach..=reach {
        let Some(z) = c.wrap().z(i64::from(den.z)+dz) else { continue; };
        let x = i64::from(den.x)+dx;
        if view.water_depth_m(x,den.y,z) > 0.0 || !(1..=room).all(|dy| den.y.checked_add(dy).is_some_and(|y| y < c.height && !view.material_at(x,y,z).is_solid())) {
            return Err("the den needs a dry footprint and headroom".into());
        }
    }}
    Ok(())
}

/// Found the bonded adults at this den and install each lineage controller.
pub fn found_group_at(
    world: &World, fauna: &mut Fauna, founder: Founder, den: Site,
    stores: StartingStores, size: Option<usize>, heading: f64,
) -> Result<Vec<u64>, String> {
    check_den_site(world, fauna, founder, den)?;
    let table = fauna.config().founder(founder).pack.ok_or("this lineage has no pack table")?;
    let members = fauna.found_group(world, den, founder, stores, heading, size.unwrap_or(table.pack_size));
    if members.is_empty() {
        return Err("the den placement was refused".into());
    }
    for &id in &members {
        fauna.install_founder_controller(id, founder);
    }
    Ok(members)
}

/// **The founding egg bank** (§2.9, §2.13): `clutches` clutches of `founder`'s own size
/// (the lanternjaw's, shipped), buried on faces where its prey stand — spread over the
/// prey, so a component with more prey gets more of the bank — and nowhere else. The
/// eggs buried, or why none could be.
pub fn bury_founding_clutches(
    world: &World,
    flora: &Flora,
    fauna: &mut Fauna,
    founder: Founder,
    clutches: usize,
) -> Result<usize, String> {
    let _ = flora;
    let (_, prey) = prey_components(world, fauna, founder);
    if prey.is_empty() {
        return Err(
            format!(
                "no prey component: none of its prey stands anywhere a {} could walk, so \
                 no egg bank is buried",
                founder.name()
            ),
        );
    }
    let faces: Vec<Site> = prey.values().flatten().copied().collect();
    let eggs = fauna
        .config()
        .founder(founder)
        .core
        .reproduction
        .clutch_size
        .max(1);
    let mut buried = 0usize;
    for site in strided(&faces, clutches) {
        if fauna.apply(
            world,
            FaunaCommand::BuryClutch {
                site,
                lineage: founder,
                eggs,
            },
        ) {
            buried += eggs as usize;
        }
    }
    if buried == 0 {
        return Err("no prey face would take a clutch".to_string());
    }
    Ok(buried)
}

/// A **loaded** layer's heuristics: the recipes, and a fresh controller on every standing
/// founder body. Controllers and recipes are not saved (`Fauna`'s `serde(skip)`), so a
/// layer read back from bytes has animals with nothing driving them until this runs. A
/// policy-driven lineage is re-installed over it by its driver afterwards.
pub fn reinstall_heuristics(fauna: &mut Fauna) {
    install_heuristics(fauna);
    let bodies: Vec<(u64, Founder)> = fauna
        .view()
        .animals
        .iter()
        .filter_map(|a| a.founder.map(|f| (a.id, f)))
        .collect();
    for (id, founder) in bodies {
        fauna.install_founder_controller(id, founder);
    }
}

/// How a seeded founder arrives: **grown and full** (night survival 1a, 2026-10-02; half
/// a reserve since the mass round of 2026-09-29). At the shipped x30 mass the old
/// half-grown, empty arrival (the arenas' `StartingStores::HUNGRY`) starved founders on
/// the terrarium before they settled. A full founder enters its lineage's first sleep at
/// a full reserve. The numbers are
/// [`cubarium_voxel_fauna::FoundingConfig::arrival_body`] and `arrival_reserve`.
pub fn founder_arrival(founding: &cubarium_voxel_fauna::FoundingConfig) -> StartingStores {
    StartingStores {
        body: founding.arrival_body,
        reserve: founding.arrival_reserve,
    }
}

/// Every founder body in `fauna` given its arrival stomach,
/// [`cubarium_voxel_fauna::FoundingConfig::arrival_stomach`] of its capacity
/// ([`Fauna::set_arrival_stomach`]). The seeder's last step.
pub fn arrive_fed(fauna: &mut Fauna) {
    let share = fauna.config().founding.arrival_stomach;
    let ids: Vec<u64> = fauna.view().animals.iter().filter(|a| a.founder.is_some()).map(|a| a.id).collect();
    for id in ids {
        fauna.set_arrival_stomach(id, share);
    }
}

/// One founder body on a support face, arriving as [`founder_arrival`], with its own
/// heuristic installed. Returns whether the layer accepted it.
fn introduce_founder(
    world: &World,
    fauna: &mut Fauna,
    founder: Founder,
    site: Site,
    heading_rad: f64,
    stores: StartingStores,
) -> bool {
    if !fauna.apply(
        world,
        FaunaCommand::IntroduceFounderOnFace {
            site,
            founder,
            stores,
            heading_rad,
        },
    ) {
        return false;
    }
    let id = fauna.view().ledger.births - 1;
    fauna.install_founder_controller(id, founder)
}

/// Headings spread evenly around the circle, one per body. Deterministic, and nothing
/// about the world reaches it: a founder is not aimed at its food.
fn spread_heading(k: usize, of: usize) -> f64 {
    std::f64::consts::TAU * (k as f64) / (of.max(1) as f64)
}

/// The faces a browser founder could actually live on: its adult body fits, the water
/// is wadeable, its mouth reaches a **foliage layer with stock** of a stand its diet
/// accepts — the tick's own band and per-layer scan, not the crown top against the band
/// — and the walk from there reaches a **second** stand.
///
/// The last one is why this returns nothing rather than falling back to bare soil. A
/// founder browses through a 2 m cone with no target search; a body on ground whose only
/// stand is the one it is standing under eats that stand and then has nowhere to go.
#[cfg(test)]
fn browser_faces(view: &VoxelView<'_>, fv: &FloraView<'_>, fauna: &Fauna) -> Vec<Site> {
    let phys = *fauna.config().founder(Founder::Browser);
    let map = RouteMap::for_founder(view, &phys);
    let food = food_on(&map, view, fv, &phys);
    faces_at_food(&map, &food, view, fv, phys.diet)
}

/// [`browser_faces`]' rule for any diet, on a route map and its food already built: the
/// faces of an [`cubarium_voxel_fauna::FoundingSite::AtFood`] lineage.
#[cfg(test)]
fn faces_at_food(
    map: &RouteMap,
    food: &BTreeMap<usize, ComponentFood>,
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    diet: cubarium_voxel_fauna::Diet,
) -> Vec<Site> {
    let mut out: Vec<Site> = Vec::new();
    for stand in fv.stands.iter().filter(|s| s.foliage > 0.0) {
        for layer in fv.layers(stand) {
            for i in map.faces_reaching_layer(fv, view, stand, &layer, diet) {
                // The walk: one rule, `walkable_components` over every face this body
                // could stand on, with the lineage's climb
                // (`design/handoffs/voxel-founder-step-2026-09-22.md`). A component
                // holding only one stand is a dead end.
                if food
                    .get(&map.components[i])
                    .is_some_and(|f| f.stands >= 2)
                {
                    out.push(map.faces[i]);
                }
            }
        }
    }
    // A film-eater (roster R2b) stands on the film itself: a face holding film, in a
    // component with a second film site to go to when this one is grazed bare.
    if diet.eats(cubarium_voxel_fauna::Food::Film) {
        for g in fv.ground.iter().filter(|g| g.film > 0.0) {
            // The film face itself, not a neighbour whose mouth reaches it.
            for i in map.faces_reaching_pool(g.site) {
                if map.faces[i] == g.site
                    && food
                        .get(&map.components[i])
                        .is_some_and(|f| f.stands >= 2)
                {
                    out.push(map.faces[i]);
                }
            }
        }
    }
    out.sort_unstable_by_key(|s| (s.y, s.x, s.z));
    out.dedup();
    out
}

/// Every support face in the world, at any height, sorted low to high: the ground, the
/// shelves and the hollow floors alike. A strided sample of it spreads over the whole
/// strip rather than one end of it.
pub fn support_sites(world: &World) -> Vec<Site> {
    let view = world.view();
    let c = world.config();
    // Iterating x in 0..width then z in 0..depth visits columns in ascending (x, z)
    // order; bucketing by y produces exact (y, x, z) sorted order in O(N) without sorting.
    let mut by_y: Vec<Vec<Site>> = vec![Vec::new(); c.height as usize];
    for x in 0..c.width {
        let xi = i64::from(x);
        for z in 0..c.depth {
            for y in view.supports_in_column(xi, z) {
                by_y[y as usize].push(Site { x, y, z });
            }
        }
    }
    let total: usize = by_y.iter().map(Vec::len).sum();
    let mut out = Vec::with_capacity(total);
    for mut bucket in by_y {
        out.append(&mut bucket);
    }
    out
}

/// Whether a founder of this species could **establish and then keep standing** here:
/// the flora layer's own establishment gates on the terrain as it is, and its
/// adult-upkeep check on the light. Nothing about the rule lives in the host.
fn suitable(view: &VoxelView<'_>, site: Site, sc: &SpeciesConfig, sky: f64) -> bool {
    establishment_gates_with_sky(view, site, sc, sky, 0.0, 0.0).passes()
        && adult_light_cover(sc, sky) >= 1.0
}

/// The ring's **lake** as a per-cell mask: the cells of [`cubarium_voxel::hydrate::lake`],
/// the lowest standing water the sky sees, read off the world as it stands.
fn lake_cells(world: &World) -> Vec<bool> {
    let _profile = cubarium_voxel::profile::founding::span("lake_cells");
    let mut mask = vec![false; world.config().cells()];
    for i in cubarium_voxel::hydrate::lake(world).cells {
        mask[i] = true;
    }
    mask
}

/// Whether `site` is a **lake margin**: lake water stands on its face, or on the highest
/// face at or below it in one of its four neighbouring columns — the flora layer's
/// standing-water-beside rule with the water restricted to the lake.
///
/// Why the lake and nothing else (seeder-sites, 2026-09-23). A siphonreed needs settled
/// standing water beside it for life, and after the pre-roll the rings hold two kinds:
/// the lake, which the outlet's datum, the water table and the river keep, and puddles
/// the hydrated sheet and the opening shower leave on the loam above it, which drain into
/// the soil. Measured with no plants on `default` seeds 1–4 and `small` 1: of the reed's
/// eligible faces, the lake's margins kept their water 99–100 % at 2 h (s4 63 % at 4 h),
/// while the puddle banks the seeder used to pick went 0.20 → 0.07 m (s1) and
/// 0.16 → 0.05 m (s3) inside the hour and the reeds on them died. A longer settle would
/// find the same thing at a minute or more of startup on the larger worlds; the lake is
/// already a derived reading. The desk terrarium's reeds were all on lake margins
/// already (s1 64/64, s2 57/57), so it is unchanged.
fn lake_margin(view: &VoxelView<'_>, lake: &[bool], site: Site) -> bool {
    let c = view.config;
    let wet = |x: i64, y: u32, z: u32| y + 1 < c.height && lake[c.index(x, y + 1, z)];
    let x = i64::from(site.x);
    if wet(x, site.y, site.z) {
        return true;
    }
    for (dx, dz) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
        let Some(nz) = c.wrap().z(i64::from(site.z) + dz) else {
            continue;
        };
        let nx = x + dx;
        if let Some(y) = (0..=site.y).rev().find(|&y| view.is_support(nx, y, nz))
            && wet(nx, y, nz)
        {
            return true;
        }
    }
    false
}

/// Which producer *prefers* a support face: the wetland one where water stands on it, the
/// rock cushion on bare rock, then one of the soil species by height band. **Composition,
/// not suitability** — [`suitable`] has already said the species may live here, and this
/// only decides who gets first refusal, so the picture comes out banded by landform.
fn prefers(view: &VoxelView<'_>, site: Site, highest_y: u32) -> Species {
    let x = i64::from(site.x);
    if view.water_depth_m(x, site.y, site.z) > 0.0 {
        return Species::Umbrellafrond;
    }
    if view.material_at(x, site.y, site.z) == Material::Rock {
        return Species::Stonecushion;
    }
    let rel = f64::from(site.y) / f64::from(highest_y.max(1));
    if rel > 0.62 {
        Species::Bloomcrown
    } else if rel > 0.38 {
        Species::Springturf
    } else {
        Species::Velvetpad
    }
}

/// Take `shade` of the sky away from every site a new crown stands over: how much of a
/// site's sky a crown over it removes is `FloraConfig::founder_canopy_shade`. A
/// **placement** proxy and not the light model: the flora layer computes real shading
/// every tick, and what this does is stop the seeder from planting a second founder in a
/// spot the first one has just put in shade (plan §5: "recheck light suitability as
/// canopies are placed").
#[allow(clippy::too_many_arguments)]
fn shade_under(
    sites: &[Site],
    sky: &mut [f64],
    at: Site,
    sc: &SpeciesConfig,
    wood: f64,
    wrap: cubarium_voxel::Wrap,
    voxel_m: f64,
    shade: f64,
) {
    let _profile = cubarium_voxel::profile::founding::span("shade_under");
    let radius = sc.crown_radius(wood, voxel_m).max(0.0);
    let top = at.y + sc.crown_voxels(wood, voxel_m);
    for (i, s) in sites.iter().enumerate() {
        if s.y > top {
            continue;
        }
        let dx = f64::from(wrapped(s.x, at.x, wrap.width));
        let dz = f64::from(z_apart(s.z, at.z, wrap));
        if dx * dx + dz * dz <= radius * radius {
            sky[i] *= 1.0 - shade;
        }
    }
}

/// Membership without scanning the growing ordered list. Keep every push, including
/// duplicates, for the public placement API; no hash iteration determines placement.
#[derive(Default)]
struct TakenSites {
    ordered: Vec<Site>,
    members: FxHashSet<Site>,
}

impl From<Vec<Site>> for TakenSites {
    fn from(ordered: Vec<Site>) -> Self {
        let members = ordered.iter().copied().collect();
        Self { ordered, members }
    }
}

impl TakenSites {
    fn contains(&self, site: &Site) -> bool {
        self.members.contains(site)
    }

    fn push(&mut self, site: Site) {
        self.ordered.push(site);
        self.members.insert(site);
    }
}

/// Match `position`, including its first-occurrence rule for duplicate sites.
fn first_site_indices(sites: &[Site]) -> FxHashMap<Site, usize> {
    let mut first = FxHashMap::default();
    first.reserve(sites.len());
    for (i, &site) in sites.iter().enumerate() {
        first.entry(site).or_insert(i);
    }
    first
}

/// Reuse the host's configured compute pool; don't create workers for serial callers.
fn compute_pool() -> Option<&'static TaskPool> {
    ComputeTaskPool::try_get().map(|p| &**p)
}

/// Pure queries in fixed contiguous slots; callers reduce in input order.
fn ordered_map<T: Sync, R: Send>(
    input: &[T], pool: Option<&TaskPool>, query: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    ordered_ranges(input.len(), pool, |range| input[range].iter().map(&query).collect())
}

/// Split by logical index so each worker can walk its range across plant slabs.
fn ordered_ranges<R: Send>(
    len: usize, pool: Option<&TaskPool>, read: impl Fn(std::ops::Range<usize>) -> Vec<R> + Sync,
) -> Vec<R> {
    let Some(pool) = pool.filter(|p| p.thread_num() > 1 && len > 0) else {
        return read(0..len);
    };
    let chunk = len.div_ceil(pool.thread_num());
    let mut output: Vec<Vec<R>> = (0..len.div_ceil(chunk)).map(|_| Vec::new()).collect();
    pool.scope(|scope| {
        for (start, output) in (0..len).step_by(chunk).zip(&mut output) {
            let read = &read;
            scope.spawn(async move { *output = read(start..(start + chunk).min(len)); });
        }
    });
    output.into_iter().flatten().collect()
}

/// **Whether rule 9 would found at least one mycelium network** on this fresh world (MYC-SWITCH):
/// some face of `sites` that [`cubarium_voxel_flora::mycelium_founds_bare`] takes from its
/// darkness alone. Founding lays logs and the world grows litter later, which only add
/// candidates. Same pure existential gate as a serial scan; each worker stops at its first
/// match.
pub(crate) fn dark_food_habitat(world: &World, sites: &[Site], flora: &FloraConfig) -> bool {
    dark_food_habitat_on_pool(world, sites, flora, compute_pool())
}

fn dark_food_habitat_on_pool(world: &World, sites: &[Site], flora: &FloraConfig, pool: Option<&TaskPool>) -> bool {
    let view = world.view();
    let chunk = sites.len().div_ceil(pool.map_or(1, TaskPool::thread_num)).max(1);
    let chunks: Vec<_> = sites.chunks(chunk).collect();
    ordered_map(&chunks, pool, |chunk| chunk.iter().any(|s|
        cubarium_voxel_flora::mycelium_founds_bare(flora, &view, *s)
    )).into_iter().any(|found| found)
}

/// Each query keeps its arithmetic unchanged and writes its own fixed slot.
fn site_sky(world: &World, sites: &[Site], pool: Option<&TaskPool>) -> Vec<f64> {
    let view = world.view();
    let query = |s: &Site| view.sky_visibility(i64::from(s.x), s.y, s.z);
    let Some(pool) = pool.filter(|p| p.thread_num() > 1) else {
        return sites.iter().map(query).collect();
    };
    let mut sky = vec![0.0; sites.len()];
    let chunk = sites.len().div_ceil(pool.thread_num()).max(1);
    pool.scope(|scope| {
        for (input, output) in sites.chunks(chunk).zip(sky.chunks_mut(chunk)) {
            let query = &query;
            scope.spawn(async move {
                for (s, light) in input.iter().zip(output) {
                    *light = query(s);
                }
            });
        }
    });
    sky
}

/// Where `site` sits in a list built by [`support_sites`].
#[cfg(test)]
fn index_of(sites: &[Site], site: Site) -> Option<usize> {
    let _profile = cubarium_voxel::profile::founding::span("index_of");
    sites
        .iter()
        .position(|s| s.x == site.x && s.y == site.y && s.z == site.z)
}

/// The shorter of the two ways round the ring, in voxels.
fn wrapped(a: u32, b: u32, width: u32) -> u32 {
    let d = a.abs_diff(b);
    d.min(width.saturating_sub(d))
}

/// WRAP-FAUNA: how many rows apart `a` and `b` are: the shorter way round a torus, straight
/// across a ring.
fn z_apart(a: u32, b: u32, wrap: cubarium_voxel::Wrap) -> u32 {
    if wrap.wrap_z { wrapped(a, b, wrap.depth) } else { a.abs_diff(b) }
}

/// WRAP-FAUNA: `|a - b|` in metres the shorter way round an axis `period` metres round
/// (0: straight across, signed), as the ring's `x` is measured here.
fn axis_gap(a: f64, b: f64, period: f64) -> f64 {
    if period > 0.0 {
        let d = (a - b).rem_euclid(period);
        d.min(period - d)
    } else {
        a - b
    }
}

/// A fixed stride sample of `want` items out of `pool`: the whole pool spread over, never
/// the same end of it twice. Returns fewer when the pool is smaller than `want`.
fn strided<T: Copy>(pool: &[T], want: usize) -> Vec<T> {
    if pool.is_empty() || want == 0 {
        return Vec::new();
    }
    let stride = (pool.len() / want).max(1);
    pool.iter().step_by(stride).take(want).copied().collect()
}

/// **The order colony anchors are looked for in** when a species spreads its founders
/// ([`cubarium_voxel_flora::SpeciesConfig::founder_spread`], `spread` > 0): the ordered
/// `pool` read at a stride `t = ⌊1 + spread · (n / colonies − 1)⌋`, `colonies` =
/// `⌈want / patch⌉`, pass after pass — `0, t, 2t, …`, then `1, 1 + t, …` — so every face
/// appears once and the first pass's anchors fall evenly over the whole order. At a stride
/// of 1 (spread 0, or a pool no bigger than its colonies) the pool comes back as it is.
fn spread_order(pool: &[Site], want: usize, patch: usize, spread: f64) -> Vec<Site> {
    let n = pool.len();
    let colonies = want.div_ceil(patch.max(1)).max(1);
    let even = n as f64 / colonies as f64;
    let stride = (1.0 + spread.clamp(0.0, 1.0) * (even - 1.0).max(0.0)).floor().max(1.0) as usize;
    (0..stride.min(n.max(1))).flat_map(|start| pool.iter().skip(start).step_by(stride).copied()).collect()
}

/// Patch centres at least `spacing` voxels apart, each grown into a colony over the
/// **connected** suitable faces around it: neighbouring columns whose support faces are
/// within `rise` voxels of each other, which is the same neighbourhood the generator's
/// walkability check uses. Gaps between colonies are what the spacing is for, and a
/// colony never leaves the habitat the species was already allowed.
fn colonies(
    pool: &[Site],
    want: usize,
    patch_size: usize,
    spacing: u32,
    wrap: cubarium_voxel::Wrap,
    rise: u32,
) -> Vec<Site> {
    let mut out: Vec<Site> = Vec::with_capacity(want.min(pool.len()));
    place_colonies(pool, want, patch_size, spacing, wrap, rise, |site| {
        out.push(site);
        true
    });
    out
}

/// **Founding places what a species asks for** (STONECUSHION-2, Wrysk 2026-12-08: founder
/// shade fixed for every ground cover). [`colonies`]' walk, offering each face to `place`
/// as it is reached: a face `place` refuses (a crown placed earlier in this founding has
/// shaded it under the species' light floor, or the flora layer would not seed it) does
/// not count against the colony, and the walk goes on through it to the next face, so a
/// colony still gets `patch_size` founders and the species `want`, while the habitat
/// lasts. Before, the list was fixed first and a refused face was simply lost (turf asked
/// for 242 founders on the rocky terrarium and got 92). With `place` accepting every face
/// this is exactly [`colonies`]. Returns how many were placed.
fn place_colonies(
    pool: &[Site],
    want: usize,
    patch_size: usize,
    spacing: u32,
    wrap: cubarium_voxel::Wrap,
    rise: u32,
    mut place: impl FnMut(Site) -> bool,
) -> usize {
    let _profile = cubarium_voxel::profile::founding::span("colonies");
    let width = wrap.width;
    let count = want.min(pool.len());
    if count == 0 {
        return 0;
    }
    let mut columns: FxHashMap<(u32, u32), Vec<usize>> = FxHashMap::default();
    for (i, site) in pool.iter().enumerate() {
        columns.entry((site.x, site.z)).or_default().push(i);
    }
    let mut placed = 0usize;
    let mut anchors: Vec<Site> = Vec::new();
    let mut taken = vec![false; pool.len()];
    for (i, &anchor) in pool.iter().enumerate() {
        if placed >= count {
            break;
        }
        if taken[i]
            || anchors
                .iter()
                .any(|a| wrapped(a.x, anchor.x, width) + z_apart(a.z, anchor.z, wrap) < spacing)
        {
            continue;
        }
        anchors.push(anchor);
        // Grow the colony: a depth-first walk (the queue is a stack) over the pool's own adjacency, so a clump runs along its ledge.
        let mut queue = vec![i];
        let mut grown = 0;
        taken[i] = true;
        while let Some(k) = queue.pop() {
            // A refused face is passed over, not counted: the walk goes on through it.
            if place(pool[k]) {
                placed += 1;
                grown += 1;
                if grown >= patch_size || placed >= count {
                    break;
                }
            }
            let here = pool[k];
            let mut adjacent = Vec::new();
            for (dx, dz) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                let Some(column) = wrap.step(here.x, here.z, dx, dz) else { continue };
                if let Some(indices) = columns.get(&column) { adjacent.extend_from_slice(indices); }
            }
            adjacent.sort_unstable();
            adjacent.dedup(); // A one/two-column period can alias neighbour columns.
            for j in adjacent {
                let other = pool[j];
                if !taken[j] && wrapped(other.x, here.x, width) + z_apart(other.z, here.z, wrap) == 1
                    && other.y.abs_diff(here.y) <= rise {
                    taken[j] = true;
                    queue.push(j);
                }
            }
        }
    }
    placed
}

#[cfg(test)]
mod tests {

    /// Bodies founded, the tree-guard colonies left out: they are founded one per host
    /// whatever a preset's counts (COLONY C3, on by default), so "nothing else was founded"
    /// reads the lineages a preset counts.
    fn walkers(got: &Seeded) -> usize {
        got.founders.iter().enumerate().filter(|(k, _)| *k != Founder::Colony.index()).map(|(_, n)| n).sum()
    }
    use super::*;
    use cubarium_voxel::Config;

    #[test]
    fn indexed_colonies_match_scan_order_on_shelves_duplicates_and_narrow_seams() {
        for width in [1, 2, 5] {
            for depth in [1, 2, 4] {
                for wrap in [cubarium_voxel::Wrap::ring(width, depth), cubarium_voxel::Wrap::torus(width, depth)] {
                    let mut pool = Vec::new();
                    for z in 0..depth { for x in 0..width {
                        pool.push(Site { x, y: 2, z });
                        if (x + z) % 2 == 0 { pool.push(Site { x, y: 5, z }); }
                    }}
                    pool.reverse();
                    pool.push(pool[0]);
                    for rise in [0, 3] { for patch in [0, 1, 4] { for spacing in [0, 2, 7] {
                        assert_eq!(colonies(&pool, pool.len() - 1, patch, spacing, wrap, rise),
                            colonies_scan_oracle(&pool, pool.len() - 1, patch, spacing, wrap, rise));
                    }}}
                    assert!(colonies(&pool, 0, 4, 2, wrap, 1).is_empty());
                }
            }
        }
        // Ascending neighbour indices are pushed onto a stack: the last is grown first.
        let pool = [Site { x: 1, y: 2, z: 1 }, Site { x: 0, y: 2, z: 1 }, Site { x: 2, y: 2, z: 1 }];
        assert_eq!(colonies(&pool, 2, 2, 0, cubarium_voxel::Wrap::ring(4, 3), 0), [pool[0], pool[2]]);
    }

    /// STONECUSHION-2: a face the placement refuses is replaced by the colony walk's next
    /// face. On a straight shelf x 0..16 where a founder shades its two neighbours (the
    /// placement refuses a face next to a placed one), worked by hand:
    /// - one colony of 4: the walk 0, 1, 2, ... places 0, 2, 4, 6;
    /// - colonies of 2 at spacing 4, 6 wanted: 0, 2 | 4, 6 | 8, 10. The old fixed list,
    ///   [`colonies`] then the same refusal, was 0, 1 | 4, 5 | 8, 9 and placed 0, 4, 8.
    /// With nothing refused it is exactly [`colonies`].
    #[test]
    fn place_colonies_replaces_a_refused_face_with_the_walks_next() {
        let pool: Vec<Site> = (0..16).map(|x| Site { x, y: 0, z: 0 }).collect();
        let wrap = cubarium_voxel::Wrap::ring(100, 1);
        let shaded = |placed: &[Site], s: Site| placed.iter().any(|p| p.x.abs_diff(s.x) == 1);
        let run = |want: usize, patch: usize, spacing: u32| {
            let mut placed: Vec<Site> = Vec::new();
            let n = place_colonies(&pool, want, patch, spacing, wrap, 0, |s| {
                if shaded(&placed, s) { return false; }
                placed.push(s);
                true
            });
            assert_eq!(n, placed.len());
            placed.iter().map(|s| s.x).collect::<Vec<_>>()
        };
        assert_eq!(run(4, 4, 0), [0, 2, 4, 6]);
        assert_eq!(run(6, 2, 4), [0, 2, 4, 6, 8, 10]);
        // The old rule on the same shelf: the list fixed first, a refused face lost.
        let mut old: Vec<Site> = Vec::new();
        for s in colonies(&pool, 6, 2, 4, wrap, 0) {
            if !shaded(&old, s) { old.push(s); }
        }
        assert_eq!(old.iter().map(|s| s.x).collect::<Vec<_>>(), [0, 4, 8]);
        // Nothing refused: the same faces in the same order as the fixed list.
        let mut all = Vec::new();
        place_colonies(&pool, 6, 2, 4, wrap, 0, |s| { all.push(s); true });
        assert_eq!(all, colonies(&pool, 6, 2, 4, wrap, 0));
        // Everything refused: none placed, and the walk ends.
        assert_eq!(place_colonies(&pool, 6, 2, 4, wrap, 0, |_| false), 0);
    }

    #[test]
    fn spread_order_is_a_permutation_that_puts_evenly_spaced_anchors_first() {
        let pool: Vec<Site> = (0..100).map(|x| Site { x, y: x, z: 0 }).collect();
        // Spread 0: the pool as it is, whatever the want.
        assert_eq!(spread_order(&pool, 10, 4, 0.0), pool);
        // Spread 1, 12 founders in colonies of 4: 3 colonies, one anchor every 33 faces.
        let spread = spread_order(&pool, 12, 4, 1.0);
        let mut sorted = spread.clone();
        sorted.sort();
        assert_eq!(sorted, pool, "every face once");
        assert_eq!(&spread[..4], &[pool[0], pool[33], pool[66], pool[99]]);
        assert_eq!(spread[4], pool[1]);
        // Half way: a stride of 1 + 0.5 * (33.3 - 1) = 17.
        assert_eq!(&spread_order(&pool, 12, 4, 0.5)[..3], &[pool[0], pool[17], pool[34]]);
        // A pool no bigger than its colonies, and an empty one, come back as they are.
        assert_eq!(spread_order(&pool[..3], 12, 1, 1.0), &pool[..3]);
        assert!(spread_order(&[], 5, 2, 1.0).is_empty());
        // Colonies drawn from the spread order reach the far end of a long shelf; from the
        // pool's own order they stay at its front.
        let wrap = cubarium_voxel::Wrap::ring(200, 1);
        let front = colonies(&pool, 8, 4, 5, wrap, 100);
        let spread = colonies(&spread_order(&pool, 8, 4, 1.0), 8, 4, 5, wrap, 100);
        assert!(front.iter().all(|s| s.x < 10), "{front:?}");
        assert!(spread.iter().any(|s| s.x >= 50), "{spread:?}");
        assert_eq!(spread.len(), 8);
    }

    #[test]
    fn ordered_queries_keep_duplicates_empty_inputs_and_float_reduction_order() {
        let pool = bevy_tasks::TaskPoolBuilder::new().num_threads(2).build();
        let input = [1e16_f64, 1.0, -1e16, 1.0, 1.0];
        let out = ordered_map(&input, Some(&pool), |&x| x);
        assert_eq!(out, input);
        assert_eq!(out.into_iter().sum::<f64>().to_bits(), 2.0_f64.to_bits());
        assert!(ordered_map::<u8, u8>(&[], Some(&pool), |&x| x).is_empty());
    }

    #[test]
    fn stand_queries_keep_site_order_across_uneven_worker_ranges() {
        let world = plain(128, 4);
        let mut flora = Flora::new(cubarium_voxel_flora::FloraConfig::for_voxel_size(world.config().voxel_m));
        for x in [127, 64, 0, 96, 32] {
            plant(&mut flora, &world, x, 2, Species::Bloomcrown, 0.5);
        }
        let stands = flora.view().stands;
        let pool = bevy_tasks::TaskPoolBuilder::new().num_threads(2).build();
        for workers in [None, Some(&pool)] {
            let xs = ordered_ranges(stands.len(), workers, |r| stands.range(r).map(|s| s.site.x).collect());
            assert_eq!(xs, [0, 32, 64, 96, 127]);
        }
    }

    #[test]
    fn parallel_dark_gate_matches_serial_including_empty_and_nan_thresholds() {
        let mut world = plain(8, 2);
        let at = support_sites(&world)[0];
        world.apply(cubarium_voxel::Command::SetMaterial {
            x: i64::from(at.x), y: at.y + 3, z: at.z, material: Material::Rock,
        });
        let sites = support_sites(&world);
        let pool = bevy_tasks::TaskPoolBuilder::new().num_threads(2).build();
        let view = world.view();
        // MYC-SWITCH: the gate is rule 9's bare-ground test; the darkness ramp's top moves it.
        for dark_sky_max in [-1.0, 0.0, 0.5, 1.0, f64::NAN] {
            let mut flora = cubarium_voxel_flora::FloraConfig::for_voxel_size(world.config().voxel_m);
            flora.glowcap.dark_sky_max = dark_sky_max;
            flora.glowcap.dark_sky_full = 0.0;
            let expected = sites.iter().any(|s| cubarium_voxel_flora::mycelium_founds_bare(&flora, &view, *s));
            assert_eq!(dark_food_habitat_on_pool(&world, &sites, &flora, Some(&pool)), expected);
            assert_eq!(dark_food_habitat_on_pool(&world, &sites, &flora, None), expected);
        }
        let flora = cubarium_voxel_flora::FloraConfig::for_voxel_size(world.config().voxel_m);
        assert!(!dark_food_habitat_on_pool(&world, &[], &flora, Some(&pool)));
    }

    #[test]
    fn parallel_food_queries_keep_component_totals_bit_exact() {
        let (world, mut flora, config) = family_fixture(1);
        // Include field cells as well as stands, then query distinct dietary rules.
        plant(&mut flora, &world, 14, 3, Species::Bloomcrown, 0.5);
        plant(&mut flora, &world, 18, 3, Species::Velvetpad, 0.5);
        let pool = bevy_tasks::TaskPoolBuilder::new().num_threads(2).build();
        for founder in [Founder::Browser, Founder::Blind] {
            let phys = config.founder(founder);
            let graph = RouteGraph::for_founder(&world.view(), phys, config.founding.clearance_margin_m);
            let map = route_map_on_graph(&world.view(), phys, &graph);
            let serial_reach = food_reach(&map, &world.view(), &flora.view(), phys.diet, None);
            let parallel_reach = food_reach(&map, &world.view(), &flora.view(), phys.diet, Some(&pool));
            assert_eq!(serial_reach.stands, parallel_reach.stands);
            assert_eq!(serial_reach.field, parallel_reach.field);
            assert_eq!(food_faces_reach(&map, &flora.view(), phys.diet, &serial_reach),
                food_faces_reach(&map, &flora.view(), phys.diet, &parallel_reach));
            let serial = food_on_pool(&map, &world.view(), &flora.view(), phys, None);
            let parallel = food_on_pool(&map, &world.view(), &flora.view(), phys, Some(&pool));
            assert!(!serial.is_empty());
            assert_eq!(serial.keys().collect::<Vec<_>>(), parallel.keys().collect::<Vec<_>>());
            for (c, expected) in serial {
                let actual = parallel[&c];
                assert_eq!((actual.stock.to_bits(), actual.stands, actual.producers, actual.production_per_h.to_bits()),
                    (expected.stock.to_bits(), expected.stands, expected.producers, expected.production_per_h.to_bits()));
            }
        }
    }

    #[test]
    fn nearest_food_rows_match_minimum_source_distances_and_rank() {
        let (world, _, config) = family_fixture(1);
        let graph = RouteGraph::for_founder(&world.view(), config.founder(Founder::Browser), 0.0);
        let sources = [Site { x: 4, y: 2, z: 3 }, Site { x: 16, y: 2, z: 3 }, Site { x: 4, y: 2, z: 3 }];
        let mut expected = FxHashMap::<usize, u32>::default();
        for source in sources {
            for (i, d) in graph.distances(graph.face(source).unwrap(), u32::MAX) {
                expected.entry(i).and_modify(|old| *old = (*old).min(d)).or_insert(d);
            }
        }
        let actual = nearest_food_faces(&graph, &sources, 7);
        assert_eq!(actual.len(), expected.len());
        for (i, d) in expected { assert_eq!(actual[&graph.faces[i]], (d, placement_rank(7, graph.faces[i]))); }
        assert!(nearest_food_faces(&graph, &[], 7).is_empty());
    }

    fn colonies_scan_oracle(
        pool: &[Site],
        want: usize,
        patch_size: usize,
        spacing: u32,
        wrap: cubarium_voxel::Wrap,
        rise: u32,
    ) -> Vec<Site> {
        let width = wrap.width;
        let count = want.min(pool.len());
        if count == 0 {
            return Vec::new();
        }
        let mut out: Vec<Site> = Vec::with_capacity(count);
        let mut anchors: Vec<Site> = Vec::new();
        let mut taken = vec![false; pool.len()];
        for (i, &anchor) in pool.iter().enumerate() {
            if out.len() >= count {
                break;
            }
            if taken[i]
                || anchors
                    .iter()
                    .any(|a| wrapped(a.x, anchor.x, width) + z_apart(a.z, anchor.z, wrap) < spacing)
            {
                continue;
            }
            anchors.push(anchor);
            // Grow the colony: a depth-first walk (the queue is a stack) over the pool's own adjacency, so a clump runs along its ledge.
            let mut queue = vec![i];
            let mut grown = 0;
            taken[i] = true;
            while let Some(k) = queue.pop() {
                out.push(pool[k]);
                grown += 1;
                if grown >= patch_size || out.len() >= count {
                    break;
                }
                let here = pool[k];
                for (j, &other) in pool.iter().enumerate() {
                    if taken[j] {
                        continue;
                    }
                    let dx = wrapped(other.x, here.x, width);
                    let dz = z_apart(other.z, here.z, wrap);
                    if dx + dz == 1 && other.y.abs_diff(here.y) <= rise {
                        taken[j] = true;
                        queue.push(j);
                    }
                }
            }
        }
        out
    }

    #[test]
    fn taken_sites_exclude_later_species_without_losing_order_or_height() {
        let ground = Site { x: 2, y: 1, z: 0 };
        let shelf = Site { y: 4, ..ground };
        let other = Site { x: 3, ..ground };
        let mut taken = TakenSites::from(vec![ground, ground]);
        let next_species: Vec<_> = [shelf, ground, other].into_iter()
            .filter(|s| !taken.contains(s)).collect();
        assert_eq!(next_species, [shelf, other]);
        taken.push(shelf);
        assert!(taken.contains(&ground));
        assert!(taken.contains(&shelf));
        assert!(!taken.contains(&other));
        assert_eq!(taken.ordered, [ground, ground, shelf]);
        assert_eq!(first_site_indices(&[shelf, ground, shelf])[&shelf], 0);
        assert_eq!(first_site_indices(&[shelf, ground, shelf])[&ground], 1);
    }

    #[test]
    fn parallel_site_sky_matches_serial_bits_under_an_overhang() {
        let mut world = plain(8, 2);
        let at = support_sites(&world)[0];
        world.apply(cubarium_voxel::Command::SetMaterial {
            x: i64::from(at.x), y: at.y + 3, z: at.z, material: Material::Rock,
        });
        let mut sites = support_sites(&world);
        sites.reverse(); // Results must follow the caller's order, including duplicates.
        sites.extend([at, at]);
        let serial = site_sky(&world.clone(), &sites, None);
        let pool = bevy_tasks::TaskPoolBuilder::new().num_threads(2).build();
        let parallel = site_sky(&world, &sites, Some(&pool));
        assert_eq!(parallel.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
            serial.iter().map(|x| x.to_bits()).collect::<Vec<_>>());
        assert!(serial.iter().any(|&light| light < serial[0]), "the roof shades its floor");
        assert!(site_sky(&world, &[], Some(&pool)).is_empty());
    }

    #[test]
    fn cached_source_sort_keeps_wrapped_distance_rank_and_duplicates() {
        let world = plain(8, 2);
        let v = world.config().voxel_m;
        let site = |x| Site { x, y: 1, z: 0 };
        let mut pool = vec![site(3), site(6), site(1), site(0), site(6)];
        sort_near_sources(&mut pool, &world, &[(0.5 * v, 0.5 * v)]);
        // Distances in voxels: 0, 1, 2 (across the x seam), 2, 3.
        assert_eq!(pool, [site(0), site(1), site(6), site(6), site(3)]);
        let mut tied = vec![site(7), site(1), site(7)];
        let mut expected = tied.clone();
        expected.sort_by_key(|s| placement_rank(world.config().seed, *s));
        sort_near_sources(&mut tied, &world, &[(0.5 * v, 0.5 * v)]);
        assert_eq!(tied, expected);
        // No sources: every distance is +infinity, leaving the original rank tiebreak.
        sort_near_sources(&mut tied, &world, &[]);
        assert_eq!(tied, expected);
    }

    #[test]
    fn founding_routes_reuse_only_identical_geometry_inputs() {
        let world = plain(12, 4);
        let fauna = Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder());
        let phys = *fauna.config().founder(Founder::Browser);
        let mut routes = FoundingRoutes::new(&world);
        let graph = routes.graph(&phys, 0.0);
        assert!(Arc::ptr_eq(&graph, &routes.graph(&phys, 0.0)));
        let direct_graph = RouteGraph::for_founder(&world.view(), &phys, 0.0);
        assert_eq!(graph.faces, direct_graph.faces);
        for (i, site) in graph.faces.iter().enumerate() {
            assert_eq!(graph.component_of(*site), direct_graph.component_of(*site));
            assert_eq!(graph.neighbours(i).collect::<Vec<_>>(), direct_graph.neighbours(i).collect::<Vec<_>>());
        }
        assert!(!Arc::ptr_eq(&graph, &routes.graph(&phys, -0.0)));
        // The adult's authored size is what the graph reads (`body_max` scales only a
        // growing body, never the adult's): a wider adult is a different graph.
        let mut larger = phys;
        larger.adult_width_m *= 2.0;
        assert!(!Arc::ptr_eq(&graph, &routes.graph(&larger, 0.0)));
        let first = routes.map(&phys, 0.0, &graph);
        let again = routes.map(&phys, 0.0, &graph);
        assert!(Arc::ptr_eq(&first, &again));
        let direct = route_map_on_graph(&world.view(), &phys, &graph);
        assert_eq!(first.faces, direct.faces);
        assert_eq!(first.components, direct.components);
        for i in 0..first.faces.len() {
            assert_eq!(first.mouth_columns(i), direct.mouth_columns(i));
        }
        let mut climbing = phys;
        climbing.climbs_walls = !phys.climbs_walls;
        let changed = routes.graph(&climbing, 0.0);
        assert!(!Arc::ptr_eq(&graph, &changed));
        assert!(!Arc::ptr_eq(&first, &routes.map(&climbing, 0.0, &changed)));
        let margin = 0.1;
        let changed = routes.graph(&phys, margin);
        assert!(!Arc::ptr_eq(&graph, &changed));
        assert!(!Arc::ptr_eq(&first, &routes.map(&phys, margin, &changed)));
    }

    #[test]
    fn founding_route_cache_is_rebuilt_after_terrain_edit() {
        let mut world = plain(12, 4);
        let fauna = Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder());
        let phys = *fauna.config().founder(Founder::Browser);
        let before = {
            let mut routes = FoundingRoutes::new(&world);
            routes.graph(&phys, 0.0)
        };
        // The immutable borrow prevents editing while the cache is live. A new
        // borrow and cache after the edit must see the obstruction.
        let site = before.faces[0];
        world.apply(cubarium_voxel::Command::SetMaterial {
            x: i64::from(site.x), y: site.y + 1, z: site.z, material: Material::Rock,
        });
        let mut routes = FoundingRoutes::new(&world);
        let after = routes.graph(&phys, 0.0);
        assert!(before.face(site).is_some());
        assert!(after.face(site).is_none());
        let direct = RouteGraph::for_founder(&world.view(), &phys, 0.0);
        assert_eq!(after.faces, direct.faces);
        for (i, site) in after.faces.iter().enumerate() {
            assert_eq!(after.component_of(*site), direct.component_of(*site));
            assert_eq!(after.neighbours(i).collect::<Vec<_>>(), direct.neighbours(i).collect::<Vec<_>>());
        }
    }

    /// A lineage founded per world keeps its count on a bigger world; every other
    /// lineage's count grows with the land.
    #[test]
    fn a_per_world_lineage_keeps_its_count_as_the_land_grows() {
        let mut cfg = cubarium_voxel_fauna::FaunaConfig::default();
        let counts = [4; Founder::COUNT];
        cfg.founders[Founder::Chorister.index()].founding_per_world = true;
        cfg.founders[Founder::Browser.index()].founding_per_world = false;
        let at_reference = scaled_founder_counts(&cfg, counts, 1.0);
        let wider = scaled_founder_counts(&cfg, counts, 3.0);
        assert_eq!(wider[Founder::Chorister.index()], at_reference[Founder::Chorister.index()]);
        assert!(wider[Founder::Browser.index()] > at_reference[Founder::Browser.index()]);
    }

    /// WRAP-FAUNA: on a torus a colony grows across the z seam as across the x seam, and an
    /// anchor's spacing is measured the short way across it; on a ring the first and last rows
    /// are the depth apart.
    #[test]
    fn a_colony_grows_across_the_z_seam_on_a_torus_and_not_on_a_ring() {
        let d = 10u32;
        let at = |z| Site { x: 3, y: 2, z };
        let pool = [at(0), at(d - 1), at(d - 2)];
        // A spacing past the depth: one anchor only, so what is taken is its colony alone.
        let torus = colonies(&pool, 3, 3, d + 1, cubarium_voxel::Wrap::torus(16, d), 2);
        assert_eq!(torus.len(), 3, "one colony of three, grown across the z seam: {torus:?}");
        let ring = colonies(&pool, 3, 3, d + 1, cubarium_voxel::Wrap::ring(16, d), 2);
        assert_eq!(ring, vec![at(0)], "the ring's rows 0 and d - 1 do not touch");
        // Spacing: rows 1 and d - 2 are three apart across the seam, under a spacing of 4.
        let spaced = colonies(&[at(1), at(d - 2)], 2, 1, 4, cubarium_voxel::Wrap::torus(16, d), 2);
        assert_eq!(spaced.len(), 1, "a second anchor three rows away across the seam is too close: {spaced:?}");
        let spaced = colonies(&[at(1), at(d - 2)], 2, 1, 4, cubarium_voxel::Wrap::ring(16, d), 2);
        assert_eq!(spaced.len(), 2, "on a ring they are the depth less three apart: {spaced:?}");
    }

    /// A colony grows over the connected suitable faces around its own anchor, wrapping
    /// the seam, and a second anchor keeps its distance.
    #[test]
    fn a_colony_grows_over_connected_ground_and_anchors_keep_apart() {
        let at = |x, y| Site { x, y, z: 1 };
        // Four faces in a row across the seam (15, 0, 1) plus one far away and high.
        let pool = [at(0, 2), at(1, 2), at(8, 9), at(15, 2)];
        let patch = colonies(&pool, 3, 3, 4, cubarium_voxel::Wrap::ring(16, 4), 2);
        assert_eq!(
            patch.len(),
            3,
            "one colony of three, grown across the seam: {patch:?}"
        );
        assert!(
            patch.contains(&at(15, 2)),
            "the colony wrapped the ring: {patch:?}"
        );
        assert!(
            !patch.contains(&at(8, 9)),
            "it did not jump the gap: {patch:?}"
        );
        // Room for two anchors once the spacing allows it.
        let two = colonies(&pool, 2, 1, 4, cubarium_voxel::Wrap::ring(16, 4), 2);
        assert_eq!(two.len(), 2);
        assert!(two.contains(&at(8, 9)), "the far face is its own patch");
    }

    /// A roofed shelf is habitat. Every support face is a founder site — the shelf's own
    /// floor and the ground under it both — and a slab with another slab on top of it is
    /// not a face at all, so nothing is offered a place with no room over it.
    #[test]
    fn a_roofed_shelf_and_the_ground_under_it_are_both_founder_sites() {
        let cfg = Config {
            width: 8,
            height: 12,
            depth: 2,
            ..Config::default()
        };
        let mut world = World::empty(cfg.clone());
        for z in 0..cfg.depth {
            for x in 0..cfg.width as i64 {
                for y in 1..=2 {
                    world.apply(cubarium_voxel::Command::SetMaterial {
                        x,
                        y,
                        z,
                        material: Material::Soil,
                    });
                }
            }
            // A shelf over open ground at x = 4, and a double slab at x = 6.
            world.apply(cubarium_voxel::Command::SetMaterial {
                x: 4,
                y: 5,
                z,
                material: Material::Rock,
            });
            for y in 5..=7 {
                world.apply(cubarium_voxel::Command::SetMaterial {
                    x: 6,
                    y,
                    z,
                    material: Material::Rock,
                });
            }
        }
        let sites = support_sites(&world);
        let has = |x: u32, y: u32| sites.contains(&Site { x, y, z: 0 });
        assert!(has(4, 5), "the shelf's own floor is a site");
        assert!(has(4, 2), "so is the ground in its shade");
        assert!(has(6, 7), "the top of the double slab is open sky");
        assert!(!has(6, 5), "a slab with rock on it is not a face");
        assert!(!has(6, 6), "nor is the one above it");
    }

    /// Suitability is the flora layer's own gates plus its adult-upkeep check. Shade
    /// separates the two producers it is supposed to separate: the shade-tolerant
    /// wetland frond keeps a hollow floor the sun-demanding bloomcrown cannot hold.
    #[test]
    fn shade_keeps_the_bloomcrown_out_of_a_hollow_and_lets_the_frond_in() {
        let (world, flora, _, _) = seeded(crate::scene::authored(config()));
        let frond = flora.config().species(Species::Umbrellafrond).clone();
        let crown = flora.config().species(Species::Bloomcrown).clone();
        let view = world.view();
        let bright = support_sites(&world)
            .into_iter()
            .find(|s| suitable(&view, *s, &frond, 1.0))
            .expect("the authored scene has moist ground the frond can live on");
        assert!(
            suitable(&view, bright, &frond, 0.15),
            "the frond earns its keep in shade"
        );
        assert!(
            !suitable(&view, bright, &crown, 0.15),
            "the bloomcrown's own light gate shuts in the same shade"
        );
        // And a saprotroph is refused everywhere it has no substrate, which is why the
        // seeder books the log before it offers the seed.
        let cap = flora.config().species(Species::Glowcap).clone();
        assert!(
            support_sites(&world)
                .into_iter()
                .all(|s| !suitable(&view, s, &cap, 1.0)),
            "a glowcap on bare ground has nothing to eat"
        );
    }

    /// A single reachable patch is enough when its stock covers every requested founder.
    #[test]
    fn a_browser_can_found_at_one_patch_with_enough_stock() {
        let cfg = Config {
            width: 24,
            height: 16,
            depth: 4,
            ..Config::default()
        };
        let mut world = World::empty(cfg.clone());
        for z in 0..cfg.depth {
            for x in 0..cfg.width as i64 {
                for y in 1..=2 {
                    world.apply(cubarium_voxel::Command::SetMaterial {
                        x,
                        y,
                        z,
                        material: Material::Soil,
                    });
                }
            }
        }
        let mut flora = Flora::new(Default::default());
        let mut fauna = Fauna::new(at_founding(cubarium_voxel_fauna::FaunaConfig::placeholder()));
        let sc = flora.config().species(Species::Springturf).clone();
        assert!(flora.apply(
            &mut world,
            FloraCommand::Seed {
                x: 5,
                z: 1,
                species: Species::Springturf,
                wood: 0.8 * sc.wood_max,
            },
        ));
        assert!(
            browser_faces(&world.view(), &flora.view(), &fauna).is_empty(),
            "one patch is not a route to a second one"
        );
        let phys = fauna.config().founder(Founder::Browser);
        let (_, food) = lineage_food(&world.view(), &flora.view(), phys, Founder::Browser);
        let stock = food.values().map(|f| f.stock).sum::<f64>();
        assert!(stock > 0.0, "the fixture holds edible stock");
        let upkeep = founding_upkeep_per_hour(phys);
        let mut cfg = fauna.config().clone();
        cfg.founding.reference_land_m2 = 0.0;
        cfg.founding.accept_founder_hours = if upkeep > 0.0 { stock / (2.0 * 4.0 * upkeep) } else { 1.0 };
        fauna = Fauna::new(at_founding(cfg));
        let out = seed_with_founder_counts(
            &mut world,
            &mut flora,
            &mut fauna,
            [0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        );
        assert_eq!(out.founders[Founder::Browser.index()], 4);
        assert_eq!(
            out.shortfall[Founder::Browser.index()],
            0,
            "a single stocked patch can cover the requested founders: {out:?}"
        );
    }

    /// Two stocked ranges separated by full-height walls, one smaller than the other, both
    /// wider than the browser's island square ([`RouteGraph::island`]): two ranges a body
    /// can live in.
    fn family_fixture(seed: u64) -> (World, Flora, cubarium_voxel_fauna::FaunaConfig) {
        ranges_fixture(seed, 10, 26)
    }

    /// Two stocked ranges between full-height walls at `x = 0` and `x = wall` on a ring
    /// `width` columns round: the small one `x = 1..wall`, the large one the rest.
    fn ranges_fixture(seed: u64, wall: i64, width: u32) -> (World, Flora, cubarium_voxel_fauna::FaunaConfig) {
        let cfg = Config { width, height: 16, depth: 6, seed, ..Config::default() };
        let mut world = plain_with(cfg.clone());
        for x in [0i64, wall] {
            for z in 0..cfg.depth {
                for y in 3..cfg.height {
                    world.apply(cubarium_voxel::Command::SetMaterial { x, y, z, material: Material::Rock });
                }
            }
        }
        let mut flora = Flora::new(cubarium_voxel_flora::FloraConfig::for_voxel_size(cfg.voxel_m));
        plant(&mut flora, &world, 4, 3, Species::Springturf, 0.8);
        plant(&mut flora, &world, 16, 3, Species::Springturf, 0.8);
        let mut config = cubarium_voxel_fauna::FaunaConfig::placeholder();
        let phys = config.founder(Founder::Browser);
        let graph = RouteGraph::for_founder(&world.view(), phys, config.founding.clearance_margin_m);
        let (_, food) = food_on_graph(&world.view(), &flora.view(), phys, &graph);
        // The reach map also labels faces outside the body-clear graph with MAX;
        // those are never founding regions, even if their mouth can reach foliage.
        let stocked: Vec<_> = food.iter()
            .filter(|(c, f)| **c != usize::MAX && f.stock > 0.0)
            .map(|(_, f)| f).collect();
        assert_eq!(graph.components.iter().copied().collect::<std::collections::HashSet<_>>().len(), 2);
        assert_eq!(stocked.len(), 2);
        let least_stock = stocked.iter().map(|f| f.stock).fold(f64::INFINITY, f64::min);
        assert!(least_stock > 0.0);
        // Either range can carry the test's two bodies, regardless of tuned upkeep.
        config.founding.accept_founder_hours = least_stock / (4.0 * founding_upkeep_per_hour(phys));
        (world, flora, config)
    }

    fn place_family(
        world: &World,
        flora: &mut Flora,
        config: cubarium_voxel_fauna::FaunaConfig,
    ) -> (BodyPlacement, Vec<Site>, RouteGraph) {
        let graph = RouteGraph::for_founder(
            &world.view(), config.founder(Founder::Browser), config.founding.clearance_margin_m,
        );
        let stores = vec![founder_arrival(&config.founding); 2];
        let mut fauna = Fauna::new(config);
        install_heuristics(&mut fauna);
        let sites = support_sites(world);
        let wettest = vec![0.0; sites.len()];
        let out = place_bodies(world, flora, &mut fauna, Founder::Browser, &stores,
            &sites, &wettest, &mut Vec::new(), usize::MAX);
        let bodies = fauna.view().animals.iter().map(|a| a.site).collect();
        (out, bodies, graph)
    }

    /// **LS-MESA: no founder is shut in.** Seed 1 of the wide world founded both
    /// loftstriders on a mesa 33 x 31 columns across, its cliffs past their step all round:
    /// a component its own walking graph reads as an island for the adult's square, so from
    /// its first tick the body was off its graph with no way on and no drop, and it browsed
    /// the mesa for hours. Here the small range is a pit narrower than the browser's island
    /// square, stocked like the large one; whichever ranks first, together or apart, every
    /// founder stands where its live reading puts it on its graph.
    #[test]
    fn founding_never_places_a_body_on_an_island_it_cannot_leave() {
        for together in [false, true] {
            for seed in 1..=8 {
                let (world, mut flora, mut config) = ranges_fixture(seed, 8, 24);
                config.founders[Founder::Browser.index()].founding_together = together;
                let phys = *config.founder(Founder::Browser);
                let view = world.view();
                let v = world.config().voxel_m;
                let body = phys.adult_body();
                let r = body.footprint_radius();
                let own = (r / v).ceil() as u32;
                let side = RouteGraph::island_side(own);
                let pit = Site { x: 4, y: 2, z: 3 };
                let founding = RouteGraph::for_founder(&view, &phys, config.founding.clearance_margin_m);
                assert!(founding.face(pit).is_some_and(|i| founding.island(i, side)), "fixture: the pit is an island");
                let walking = config.walking_graph(&view, &phys);
                let (out, bodies, _) = place_family(&world, &mut flora, config);
                assert_eq!(out.placed, 2, "the large range carries them (seed {seed}, together {together}): {out:?}");
                for s in bodies {
                    let xz = ((f64::from(s.x) + 0.5) * v, (f64::from(s.z) + 0.5) * v);
                    let on = walking.node_under(
                        &view, s, xz, r, body.headroom_voxels(v), phys.step_limits(v), phys.wade_depth_m(&body), own,
                    );
                    assert!(on.is_some(), "seed {seed}, together {together}: a founder on {s:?} is off its graph");
                }
            }
        }
    }

    #[test]
    fn founding_together_keeps_every_body_in_one_region_across_seeds() {
        let mut selected = std::collections::HashSet::new();
        for seed in 1..=8 {
            let (world, mut flora, mut config) = family_fixture(seed);
            config.founders[Founder::Browser.index()].founding_together = true;
            let (out, bodies, graph) = place_family(&world, &mut flora, config);
            assert_eq!(out.placed, 2, "seed {seed}: {out:?}");
            let c = graph.component_of(bodies[0]).unwrap();
            assert!(bodies.iter().all(|&s| graph.component_of(s) == Some(c)), "seed {seed}");
            selected.insert(c);
        }
        assert!(selected.len() > 1, "the seeded rank still varies the selected range");
    }

    #[test]
    fn founding_min_region_faces_rejects_the_tiny_first_ranked_region() {
        for together in [false, true] {
            let (world, mut flora, mut config) = family_fixture(1);
            let graph = RouteGraph::for_founder(&world.view(), config.founder(Founder::Browser), config.founding.clearance_margin_m);
            let small = Site { x: 4, y: 2, z: 3 };
            let large = Site { x: 16, y: 2, z: 3 };
            let tiny_size = graph.component_len(graph.face(small).unwrap());
            assert!(graph.component_len(graph.face(large).unwrap()) > tiny_size);
            let phys = &mut config.founders[Founder::Browser.index()];
            phys.founding_together = together;
            phys.founding_min_region_faces = (tiny_size + 1) as u32;
            let (map, food) = food_on_graph(&world.view(), &flora.view(), phys, &graph);
            let need = config.founding.accept_founder_hours * founding_upkeep_per_hour(phys);
            // Give the tiny range the best rank, independent of today's random seed.
            let pool = [small, Site { x: 3, ..small }, large, Site { x: 15, ..large }];
            assert!(pool.iter().all(|&s| map.component_of(s).is_some()));
            let (chosen, fallback) = place_at_food(&pool, 2, &graph, phys, &food, need);
            assert_eq!(chosen.len(), 2);
            assert!(!fallback);
            assert!(chosen.iter().all(|&s| graph.component_of(s) == graph.component_of(large)));
            let (out, bodies, graph) = place_family(&world, &mut flora, config);
            assert_eq!(out.placed, 2);
            assert!(bodies.iter().all(|&s| graph.component_len(graph.face(s).unwrap()) > tiny_size));
        }
    }

    #[test]
    fn default_founding_region_knobs_preserve_the_old_placement() {
        let mut split = false;
        for seed in 1..=8 {
            let (world, mut flora, mut config) = family_fixture(seed);
            // Old named-field configs omit both knobs; serde restores the old rule.
            let mut encoded = serde_json::to_value(config.founder(Founder::Browser)).unwrap();
            let table = encoded.as_object_mut().unwrap();
            table.remove("founding_together");
            table.remove("founding_min_region_faces");
            config.founders[Founder::Browser.index()] = serde_json::from_value(encoded).unwrap();
            let phys = config.founder(Founder::Browser);
            let graph = RouteGraph::for_founder(&world.view(), phys, config.founding.clearance_margin_m);
            let (map, food) = food_on_graph(&world.view(), &flora.view(), phys, &graph);
            let nearest = nearest_food_faces(&graph, &food_faces(&map, &world.view(), &flora.view(), phys.diet), seed);
            let mut pool: Vec<_> = nearest.keys().copied().collect();
            pool.sort_by_key(|s| nearest[s]);
            let need = config.founding.accept_founder_hours * founding_upkeep_per_hour(phys);
            let old = place(&pool, 2, |s| map.component_of(s), |c, k| covers(phys, food[&c], need, k));
            let (out, bodies, graph) = place_family(&world, &mut flora, config);
            assert_eq!(out.placed, 2);
            assert!(!out.region_fallback);
            assert_eq!(bodies, old, "seed {seed}: preserve the old rank and faces");
            split |= graph.component_of(bodies[0]) != graph.component_of(bodies[1]);
        }
        assert!(split, "independent founding may split the bodies across regions");
    }

    #[test]
    fn founding_region_fallback_places_the_group_and_reports_the_shortfall() {
        let (world, mut flora, mut config) = family_fixture(1);
        let graph = RouteGraph::for_founder(&world.view(), config.founder(Founder::Browser), config.founding.clearance_margin_m);
        let largest = graph.faces.iter().enumerate().map(|(i, _)| graph.component_len(i)).max().unwrap();
        let phys = &mut config.founders[Founder::Browser.index()];
        phys.founding_together = true;
        phys.founding_min_region_faces = (largest + 1) as u32;
        let (out, bodies, graph) = place_family(&world, &mut flora, config);
        assert_eq!(out.placed, 2, "the requested bodies are still founded: {out:?}");
        assert!(out.region_fallback, "the unmet minimum is reported: {out:?}");
        assert!(bodies.iter().all(|&s| graph.component_len(graph.face(s).unwrap()) == largest));
    }

    #[test]
    fn founding_together_requires_food_for_the_whole_group() {
        let (world, flora, config) = family_fixture(1);
        let mut phys = *config.founder(Founder::Browser);
        phys.founding_together = true;
        let graph = RouteGraph::for_founder(&world.view(), &phys, config.founding.clearance_margin_m);
        let (_, mut food) = food_on_graph(&world.view(), &flora.view(), &phys, &graph);
        let small = Site { x: 4, y: 2, z: 3 };
        let large = Site { x: 16, y: 2, z: 3 };
        let c = graph.component_of(small).unwrap().label();
        let need = food[&c].stock;
        food.get_mut(&graph.component_of(large).unwrap().label()).unwrap().stock = 2.0 * need;
        let pool = [small, large, Site { x: 15, ..large }];
        let (chosen, fallback) = place_at_food(&pool, 2, &graph, &phys, &food, need);
        assert_eq!(chosen.len(), 2);
        assert!(!fallback);
        assert!(chosen.iter().all(|&s| graph.component_of(s) == graph.component_of(large)));
    }

    fn config() -> Config {
        Config {
            width: 64,
            height: 24,
            depth: 6,
            ..Config::default()
        }
    }

    /// A flat soil plain at 0.25 m: soil in `y = 1..=2`, so every column's support face
    /// is `y = 2`, with room for either body over it.
    fn plain(width: u32, depth: u32) -> World {
        plain_with(Config {
            width,
            height: 12,
            depth,
            ..Config::default()
        })
    }

    fn plain_with(cfg: Config) -> World {
        let mut world = World::empty(cfg.clone());
        for z in 0..cfg.depth {
            for x in 0..cfg.width as i64 {
                for y in 1..=2 {
                    world.apply(cubarium_voxel::Command::SetMaterial {
                        x,
                        y,
                        z,
                        material: Material::Soil,
                    });
                }
            }
        }
        world
    }

    fn plant(flora: &mut Flora, world: &World, x: u32, z: u32, species: Species, frac: f64) {
        let wood = frac * flora.config().species(species).wood_max;
        assert!(
            flora.apply(
                world,
                FloraCommand::SeedOnFace {
                    site: Site { x, y: 2, z },
                    species,
                    wood,
                },
            ),
            "{} on ({x}, 2, {z})",
            species.name()
        );
    }

    fn introduce(fauna: &mut Fauna, world: &World, founder: Founder, site: Site) {
        assert!(fauna.apply(
            world,
            FaunaCommand::IntroduceFounderOnFace {
                site,
                founder,
                stores: StartingStores::HUNGRY,
                heading_rad: 0.0,
            },
        ));
    }

    /// **The checked face is the seeded face** (item 2). Under a roofed shelf the column
    /// command resolves the roof; the face command lands on the floor it was given, for
    /// a stand and for a founder body alike.
    #[test]
    fn a_stand_and_a_founder_seeded_under_a_shelf_land_on_the_checked_face() {
        let cfg = Config {
            width: 8,
            height: 12,
            depth: 2,
            ..Config::default()
        };
        let mut world = plain_with(cfg.clone());
        for z in 0..cfg.depth {
            world.apply(cubarium_voxel::Command::SetMaterial {
                x: 4,
                y: 5,
                z,
                material: Material::Rock,
            });
        }
        let under = |z| Site { x: 4, y: 2, z };
        assert!(support_sites(&world).contains(&under(0)), "the floor is a face");

        let mut flora = Flora::new(Default::default());
        let wood = 0.8 * flora.config().species(Species::Springturf).wood_max;
        assert!(flora.apply(
            &world,
            FloraCommand::SeedOnFace {
                site: under(0),
                species: Species::Springturf,
                wood,
            },
        ));
        assert_eq!(flora.view().stands[0].site, under(0), "planted on the floor");
        // The column command, for contrast, plants the roof.
        assert!(flora.apply(
            &world,
            FloraCommand::Seed {
                x: 4,
                z: 1,
                species: Species::Springturf,
                wood,
            },
        ));
        assert!(
            flora.view().stands.iter().any(|s| s.site == Site { x: 4, y: 5, z: 1 }),
            "the column command still resolves the skyline"
        );
        // A face that is not a support face is refused.
        assert!(!flora.apply(
            &world,
            FloraCommand::SeedOnFace {
                site: Site { x: 4, y: 3, z: 0 },
                species: Species::Springturf,
                wood,
            },
        ));

        let mut fauna = Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder());
        introduce(&mut fauna, &world, Founder::Browser, under(1));
        let a = fauna.view().animals[0];
        assert_eq!(a.site, under(1), "the body stands on the floor, not the roof");
        assert!(!fauna.apply(
            &world,
            FaunaCommand::IntroduceFounderOnFace {
                site: Site { x: 4, y: 4, z: 1 },
                founder: Founder::Browser,
                stores: StartingStores::HUNGRY,
                heading_rad: 0.0,
            },
        ));
    }

    /// **Browser faces by layer** (item 3). An adult bloomcrown's crown is out of the
    /// browser's band and its rosette is in it: the faces round its stem are admitted.
    /// Crop the rosette to its grazing floor and the only in-band layer holds no edible
    /// stock, so they are refused.
    #[test]
    fn a_browser_face_is_admitted_by_a_stocked_layer_in_its_band_not_the_crown_top() {
        let world = plain(24, 6);
        let mut flora = Flora::new(cubarium_voxel_flora::FloraConfig::for_voxel_size(0.25));
        let fauna = Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder());
        // Two stands, so the "a second patch" rule is not what is being tested.
        plant(&mut flora, &world, 6, 3, Species::Bloomcrown, 0.85);
        plant(&mut flora, &world, 16, 3, Species::Bloomcrown, 0.85);
        let body = fauna.config().founder(Founder::Browser).adult_body();
        let band = body.mouth_layers(2, 0.25);
        {
            let fv = flora.view();
            let stand = &fv.stands[0];
            let layers: Vec<_> = fv.layers(stand).collect();
            assert_eq!(layers.len(), 2, "an adult: rosette and crown");
            assert!(band.contains(&layers[0].cell), "the rosette is in the band");
            assert!(layers[0].stock > 0.0, "and holds stock");
            assert!(
                !band.contains(&cubarium_voxel_fauna::crown_layer(&fv, stand)),
                "the crown top is out of it"
            );
        }
        let faces = browser_faces(&world.view(), &flora.view(), &fauna);
        assert!(!faces.is_empty(), "the rosette admits the faces round the stem");
        // How many columns from its own a mouth reaches: the probe furthest from the
        // face's centre is `2 r + reach` ahead of it (0.5625 m, 2.25 cells, for package
        // L's 0.75 m browser; the one-column rosette is at most two columns away).
        let reach_cells = ((2.0 * body.footprint_radius() + body.mouth_reach_m) / 0.25 + 0.5)
            .floor() as u32;
        assert_eq!(reach_cells, 2);
        for f in &faces {
            let near = [6u32, 16]
                .iter()
                .any(|&x| wrapped(f.x, x, 24) <= reach_cells);
            assert!(
                near && f.z.abs_diff(3) <= reach_cells,
                "{f:?} is not within a mouth's reach of a stem"
            );
        }

        let sites: Vec<Site> = flora.view().stands.iter().map(|s| s.site).collect();
        for site in sites {
            assert!(flora.take_foliage_in_layers(site, 1e9, &band).is_some());
        }
        for stand in flora.view().stands.iter() {
            let rosette = flora.view().layers(stand).next().unwrap();
            assert!(rosette.edible() <= 0.0, "cropped to its grazing floor");
        }
        assert!(
            browser_faces(&world.view(), &flora.view(), &fauna).is_empty(),
            "an in-band layer with no stock admits nothing"
        );
    }

    /// **The reachability readout splits land at a wall** (training maps): two rock walls
    /// across the ring leave two walkable areas; the readout reports both, the larger's
    /// share of the lineage's own standable faces, the one holding food, and which founder
    /// stands in the larger.
    #[test]
    fn reachability_reports_two_areas_split_by_a_wall() {
        let cfg = Config { width: 24, height: 12, depth: 4, ..Config::default() };
        let mut world = plain_with(cfg.clone());
        for x in [0i64, 8] {
            for z in 0..cfg.depth {
                for y in 3..cfg.height {
                    world.apply(cubarium_voxel::Command::SetMaterial { x, y, z, material: Material::Rock });
                }
            }
        }
        let mut flora = Flora::new(cubarium_voxel_flora::FloraConfig::for_voxel_size(0.25));
        plant(&mut flora, &world, 16, 2, Species::Springturf, 0.8);
        let mut fauna = Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder());
        introduce(&mut fauna, &world, Founder::Browser, Site { x: 4, y: 2, z: 1 });
        introduce(&mut fauna, &world, Founder::Browser, Site { x: 14, y: 2, z: 1 });
        let r = reachability(&world, &flora, &fauna)[Founder::Browser.index()];
        let map = RouteMap::for_founder(&world.view(), fauna.config().founder(Founder::Browser));
        let wide = map.faces.iter().filter(|f| f.x > 8).count();
        assert!(wide > 0 && wide < map.faces.len(), "both sides stand: {}", map.faces.len());
        assert_eq!(r.components, 2, "{r:?}");
        assert_eq!(r.faces, map.faces.len());
        assert_eq!(r.largest_faces, wide, "the wide side is the largest");
        assert!((r.largest_share - wide as f64 / map.faces.len() as f64).abs() < 1e-12);
        assert_eq!(r.food_components, 1, "only the wide side holds turf: {r:?}");
        assert!(r.largest_has_food);
        assert_eq!((r.bodies, r.bodies_in_largest), (2, 1), "{r:?}");
        assert!(!r.flyer);
    }

    /// **Two food patches joined only by bare walkable ground are one component** (item
    /// 4): the route runs over ordinary ground, not from feeding face to feeding face.
    #[test]
    fn two_patches_joined_by_bare_ground_are_one_component() {
        let world = plain(32, 4);
        let mut flora = Flora::new(cubarium_voxel_flora::FloraConfig::for_voxel_size(0.25));
        let fauna = Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder());
        plant(&mut flora, &world, 3, 1, Species::Springturf, 0.8);
        plant(&mut flora, &world, 20, 2, Species::Springturf, 0.8);
        let phys = *fauna.config().founder(Founder::Browser);
        let (map, food) = lineage_food(&world.view(), &flora.view(), &phys, Founder::Browser);
        let a = map.component_of(Site { x: 3, y: 2, z: 1 }).expect("standable");
        let b = map.component_of(Site { x: 20, y: 2, z: 2 }).expect("standable");
        assert_eq!(a, b, "one walk joins them");
        let with_food: Vec<_> = food.iter().filter(|(_, f)| f.stock > 0.0).collect();
        assert_eq!(with_food.len(), 1, "{food:?}");
        assert_eq!(with_food[0].1.stands, 2, "both patches are in it: {food:?}");
    }

    /// **The acceptance bar** (item 4, decisions §8): a browser component passes with
    /// founders up to `stock / (N · upkeep)` and fails with one more; a shredder
    /// component with starter litter and no living producer rooted in it fails until a
    /// litter-shedding stand grows there.
    #[test]
    fn acceptance_needs_n_founder_hours_of_stock_and_a_living_producer() {
        let world = plain(24, 6);
        let mut flora = Flora::new(cubarium_voxel_flora::FloraConfig::for_voxel_size(0.25));
        plant(&mut flora, &world, 6, 3, Species::Bloomcrown, 0.85);
        plant(&mut flora, &world, 16, 3, Species::Bloomcrown, 0.85);
        let probe = Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder());
        let phys = *probe.config().founder(Founder::Browser);
        let u = upkeep_per_hour(&phys);
        assert!(
            (u - phys.core.maintenance_per_s * phys.core.body_max * 3600.0).abs() < 1e-12,
            "upkeep is adult basal maintenance per hour"
        );
        let (_, food) = lineage_food(&world.view(), &flora.view(), &phys, Founder::Browser);
        let stock: f64 = food.values().map(|f| f.stock).sum();
        let fits = (stock / (cubarium_voxel_fauna::FoundingConfig::default().accept_founder_hours * u)).floor() as usize;
        assert!(fits >= 1, "the fixture feeds at least one founder: {stock} vs {u}");

        let with = |n: usize| {
            let mut fauna = Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder());
            for _ in 0..n {
                introduce(&mut fauna, &world, Founder::Browser, Site { x: 6, y: 2, z: 3 });
            }
            accept(&world, &flora, &fauna, [0, n, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])
        };
        let at = with(fits);
        let v = &at.lineages[Founder::Browser.index()];
        assert!(v.accepted && at.accepted, "{fits} founders on {stock}: {at:?}");
        assert_eq!(v.components.len(), 1);
        assert!(v.components[0].habitable);
        let over = with(fits + 1);
        assert!(
            !over.lineages[Founder::Browser.index()].accepted && !over.accepted,
            "{} founders on {stock}: {over:?}",
            fits + 1
        );

        // The shredder: litter on the ground and nothing alive to renew it.
        let founding = cubarium_voxel_fauna::FoundingConfig::default();
        let mut bare = Flora::new(cubarium_voxel_flora::FloraConfig::for_voxel_size(0.25));
        let at_site = Site { x: 4, y: 2, z: 2 };
        assert!(bare.deposit(
            at_site,
            Deposit {
                kind: DepositKind::Litter,
                organic: founding.starter_litter_organic,
                mineral: founding.starter_litter_organic * founding.starter_litter_mineral_fraction,
                energy: founding.starter_litter_organic * founding.starter_litter_energy_density,
            },
        ));
        let mut fauna = Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder());
        introduce(&mut fauna, &world, Founder::Blind, at_site);
        let got = accept(&world, &bare, &fauna, [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let v = &got.lineages[Founder::Blind.index()];
        assert!(v.components[0].food.stock >= founding.starter_litter_organic - 1e-12, "{got:?}");
        assert!(!v.accepted && !got.accepted, "litter with no producer: {got:?}");
        plant(&mut bare, &world, 12, 2, Species::Springturf, 0.8);
        let got = accept(&world, &bare, &fauna, [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(
            got.lineages[Founder::Blind.index()].accepted && got.accepted,
            "a litter-shedding stand rooted in the component: {got:?}"
        );
    }

    /// A closed, scheduled cycle over a metre of soil, with a shower that falls hard for
    /// a second and a half, stands a few centimetres deep on the ground, and soaks away.
    fn showery_plain() -> World {
        let cfg = Config {
            width: 16,
            height: 12,
            depth: 4,
            closed_water_budget: true,
            initial_atmosphere_m3: 0.5,
            rain_m_per_s: 0.04,
            // A second and a half of guaranteed shower out of a sky at RH ~0.4 (it holds
            // the world's water once over), so nothing forces a storm before it.
            climate: cubarium_voxel::weather::Climate {
                opening_min_s: 1.5,
                capacity_share: 1.0,
                ..cubarium_voxel::weather::Climate::tropical_jungle()
            },
            // The stepped pre-roll's shower is what this fixture is for.
            founding: cubarium_voxel::Founding { water_preroll: WaterPreroll::Simulate, ..Default::default() },
            ..Config::default()
        };
        let mut world = World::empty(cfg.clone());
        for z in 0..cfg.depth {
            for x in 0..cfg.width as i64 {
                for y in 1..=4 {
                    world.apply(cubarium_voxel::Command::SetMaterial {
                        x,
                        y,
                        z,
                        material: Material::Soil,
                    });
                }
            }
        }
        let water = cubarium_voxel::Water {
            inventory_m: 0.2,
            aquifer_head_m: 0.3,
            ..cubarium_voxel::Water::AUTHORED
        };
        cubarium_voxel::hydrate(&mut world, &water);
        world
    }

    /// A closed world whose lake is still **filling slowly** from below: a rock bowl with
    /// the aquifer's spring in its floor and the table half a metre over it, emptying
    /// with a time constant of about 200 s (`p·F / k` = 0.7 m³/m over 0.0035 m²/s). No
    /// sky, so no opening rain. The desk terrarium's founding in miniature: its perched
    /// pools seep into the aquifer and lift the lake through its floor for six minutes
    /// after `World::settle` has called the water settled.
    fn a_lake_still_filling(water_preroll: WaterPreroll) -> World {
        let cfg = Config {
            founding: cubarium_voxel::Founding { water_preroll, ..Default::default() },
            width: 16,
            height: 12,
            depth: 2,
            voxel_m: 0.25,
            closed_water_budget: true,
            initial_atmosphere_m3: 0.0,
            evaporation_m_per_s: 0.0,
            initial_aquifer_head_m: 1.5,
            spring_k_m2_per_s: 0.0035,
            ..Config::default()
        };
        let mut world = World::empty(cfg.clone());
        for z in 0..cfg.depth {
            for x in 0..cfg.width as i64 {
                for y in 1..=5 {
                    if (2..=13).contains(&x) && y >= 4 {
                        continue;
                    }
                    world.apply(cubarium_voxel::Command::SetMaterial {
                        x,
                        y,
                        z,
                        material: Material::Rock,
                    });
                }
            }
        }
        world.set_spring_cell(Some((3, 4, 0)));
        world
    }

    /// **The founding lake is at rest** (WX1d). A fresh closed world is founded only once
    /// its lake has stopped moving, not when `World::settle`'s one-per-cent-per-five-seconds
    /// test first passes: a lake rising for minutes by less than that per window (the desk
    /// terrarium at seed 2 founded at 17.8 m³ and rose to 42.8 m³ over the next eight
    /// minutes, drowning every lake-edge founder) is not a lake anything can be planted
    /// by. Its volume at founding is within ten per cent of where it stands ten simulated
    /// minutes later.
    #[test]
    fn a_fresh_closed_world_is_founded_with_its_lake_at_rest() {
        // The lake's rest is the stepped pre-roll's (the direct one maps the flood instead:
        // `a_lake_fed_from_below_is_on_the_direct_flood_map`).
        let mut world = a_lake_still_filling(WaterPreroll::Simulate);
        let pre = pre_roll(&mut world, true);
        let founded = cubarium_voxel::hydrate::lake(&world).volume_m3;
        for _ in 0..10 * 60 * cubarium_voxel::TICK_HZ {
            world.step();
        }
        let later = cubarium_voxel::hydrate::lake(&world).volume_m3;
        assert!(later > 0.1, "the spring filled a lake: {later}");
        assert!(
            (founded - later).abs() <= 0.1 * later,
            "founded at {founded:.4} m³, {later:.4} m³ ten minutes on: {:?}",
            pre.report
        );
    }

    /// **The direct founding maps a lake that will rise** (FOUNDING-FAST-B). The same
    /// still-filling lake, founded directly: nothing is stepped past the short settle, and
    /// the flood map stands the bowl's floor under the water table the aquifer will lift the
    /// lake to. Ten simulated minutes on, no face stands deeper than the map said it would.
    #[test]
    fn a_lake_fed_from_below_is_on_the_direct_flood_map() {
        let mut world = a_lake_still_filling(WaterPreroll::Direct);
        let pre = pre_roll(&mut world, true);
        assert!(!pre.report.opening_shower && pre.report.shower_ticks == 0 && pre.report.lake_rest_ticks == 0);
        assert_eq!(world.tick(), u64::from(pre.settle.ticks), "only the settle stepped");
        assert!(pre.settle.ticks <= world.config().founding.settle_ticks);
        let floor: Vec<usize> = (0..pre.sites.len()).filter(|&i| pre.sites[i].y == 3).collect();
        assert!(!floor.is_empty(), "the bowl has a floor");
        for _ in 0..10 * 60 * cubarium_voxel::TICK_HZ {
            world.step();
        }
        assert!(cubarium_voxel::hydrate::lake(&world).volume_m3 > 0.1, "the spring filled a lake");
        let view = world.view();
        for (i, s) in pre.sites.iter().enumerate() {
            let now = view.water_depth_m(i64::from(s.x), s.y, s.z);
            assert!(now <= pre.wettest[i] + 1e-9, "{s:?} stands under {now} m, the map said {}", pre.wettest[i]);
        }
        for &i in &floor {
            assert!(pre.wettest[i] > 0.0, "the bowl floor is on the map: {:?}", pre.sites[i]);
        }
    }

    /// **The pre-roll** (item 1). The world opens with its shower: by the time anything
    /// is planted it has fallen and ended, and a dry gap is drawn. A face that stood
    /// under more than a species' drown depth **during** the shower is not offered to
    /// that species, even though it is dry again when the founders are placed.
    #[test]
    fn the_world_opens_with_a_shower_and_a_face_it_flooded_is_not_offered() {
        let mut world = showery_plain();
        let pre = pre_roll(&mut world, true);
        assert!(pre.report.opening_shower, "{:?}", pre.report);
        assert!(world.view().ledger.rain_events >= 1, "the opening shower fell");
        assert!(!world.view().is_raining(), "and it ended");
        assert!(world.weather().gap_until() > world.tick(), "a dry gap is drawn");

        // The plain stood under water and is dry again.
        let view = world.view();
        let dried = |i: usize| {
            let s = pre.sites[i];
            view.water_depth_m(i64::from(s.x), s.y, s.z) <= 0.0
        };
        assert!(
            (0..pre.sites.len()).all(|i| pre.wettest[i] > 0.02 && dried(i)),
            "the shower flooded the plain and it drained: {:?}",
            &pre.wettest[..4]
        );

        // The drown screen is under test, not the establishment water gate: on loam the
        // calm plain's metre of soil sits below every species' establishment water, so
        // that gate is opened for both arms.
        let mut flora_cfg = cubarium_voxel_flora::FloraConfig::for_voxel_size(0.25);
        for species in Species::ALL {
            flora_cfg.species_mut(species).establish_water_min = 0.0;
        }
        let mut flora = Flora::new(flora_cfg.clone());
        let mut fauna = Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder());
        let seeded = seed_pre_rolled(&mut world, &mut flora, &mut fauna, &pre, [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(seeded.pre_roll, pre.report);
        let drowned_on = |species: Species, site: Site| {
            let i = index_of(&pre.sites, site).expect("a support face");
            pre.wettest[i] > flora_cfg.species(species).drown_depth_m
        };
        for stand in flora.view().stands.iter() {
            assert!(
                !drowned_on(stand.species, stand.site),
                "{} planted where the shower stood deeper than it can",
                stand.species.name()
            );
        }
        // The same world without the opening shower plants a species on faces the shower
        // would have drowned it on: the shower is what took them away.
        let mut calm = showery_plain();
        let calm_pre = pre_roll(&mut calm, false);
        let mut calm_flora = Flora::new(flora_cfg.clone());
        let mut calm_fauna = Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder());
        seed_pre_rolled(&mut calm, &mut calm_flora, &mut calm_fauna, &calm_pre, [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(
            calm_flora
                .view()
                .stands
                .iter()
                .any(|s| drowned_on(s.species, s.site)),
            "without the shower something is planted on a face it would have drowned on"
        );
    }

    /// ARRIVAL: these tests watch the founders the founding places, so they found in the
    /// at-founding mode by name (arrival by capacity places none at founding).
    fn at_founding(mut c: cubarium_voxel_fauna::FaunaConfig) -> cubarium_voxel_fauna::FaunaConfig {
        c.founding.arrival.mode = cubarium_voxel_fauna::ArrivalMode::AtFounding;
        c
    }

    fn seeded(world: World) -> (World, Flora, Fauna, Seeded) {
        let mut world = world;
        let mut flora = Flora::new(Default::default());
        let mut fauna = Fauna::new(at_founding(cubarium_voxel_fauna::FaunaConfig::placeholder()));
        let summary = seed(&mut world, &mut flora, &mut fauna);
        (world, flora, fauna, summary)
    }

    /// The one thing the launch needs: a populated world, from the same world bytes twice.
    #[test]
    fn the_example_habitat_is_populated_and_deterministic() {
        let a = seeded(crate::scene::authored(config())).3;
        let b = seeded(crate::scene::authored(config())).3;
        assert_eq!(a, b, "the same world seeds the same habitat");
        assert!(a.stands >= 10, "a populated picture, not a specimen: {a:?}");
        // MYC-SWITCH: the glowcap founds networks, never a stand.
        assert_eq!(a.stands_by_species[Species::Glowcap.index()], 0, "no glowcap stand is founded: {a:?}");
        assert!(a.networks > 0, "the authored scene founds glowcap networks: {a:?}");
        assert!(a.logs >= a.dark_logs, "{a:?}");
        assert!(a.animals() > 0, "something moves: {a:?}");
        // The two grazing lineages are placed as bodies; the lanternjaw arrives as a
        // founding egg bank.
        assert!(a.founding_eggs > 0, "the habitat buries its egg bank: {a:?}");
        for founder in [Founder::Blind, Founder::Browser] {
            assert!(
                a.founders[founder.index()] > 0,
                "the habitat introduces {}: {a:?}",
                founder.name()
            );
        }
        assert!(
            a.litter_tiles >= a.founders[Founder::Blind.index()],
            "every littershredder got its starter tile: {a:?}"
        );
    }

    /// Roster R0: **the founding table is config**. A preset TOML's
    /// `[fauna.founders.<lineage>] founding_count`, read through the parameter layers the
    /// host reads a file with, is the count seeded; a lineage at 0 founds nothing (no body,
    /// no starter litter); an unnamed lineage keeps its code default.
    #[test]
    fn a_lineage_at_count_zero_founds_nothing_and_a_preset_count_is_honoured() {
        let file: toml::Table = r#"
            [fauna.founders.littershredder]
            founding_count = 0
            diet = ["carrion", "litter"]
            [fauna.founders.frondgrazer]
            founding_count = 3
        "#
        .parse()
        .unwrap();
        let params = crate::params::Params::resolve(&crate::params::Layers {
            file: Some(file),
            ..Default::default()
        })
        .unwrap();
        let counts = params.fauna.founder_counts();
        use cubarium_voxel_fauna::{Diet, Food};
        assert_eq!(
            params.fauna.founder(Founder::Blind).diet,
            Diet::of(&[Food::Litter, Food::Carrion]),
            "the diet list is a knob too"
        );
        assert_eq!(counts[Founder::Blind.index()], 0);
        assert_eq!(counts[Founder::Browser.index()], 3);
        assert_eq!(
            counts[Founder::Lanternjaw.index()],
            cubarium_voxel_fauna::FaunaConfig::default().founder_counts()[Founder::Lanternjaw.index()],
            "an unnamed lineage keeps its code default"
        );
        let mut fauna_cfg = cubarium_voxel_fauna::FaunaConfig::placeholder();
        for f in Founder::ALL {
            fauna_cfg.founders[f.index()].founding_count = counts[f.index()];
        }
        let mut world = crate::scene::authored(config());
        let mut flora = Flora::new(Default::default());
        let mut fauna = Fauna::new(at_founding(fauna_cfg));
        let got = seed(&mut world, &mut flora, &mut fauna);
        assert_eq!(got.founders[Founder::Blind.index()], 0, "count 0 founds nothing: {got:?}");
        assert_eq!(got.litter_tiles, 0, "and lays no starter litter");
        assert!(
            fauna.view().animals.iter().all(|a| a.founder != Some(Founder::Blind)),
            "no littershredder anywhere"
        );
        let browsers = got.founders[Founder::Browser.index()];
        assert!((1..=3).contains(&browsers), "the preset's three, at most: {got:?}");
    }

    /// Roster R1: **a preset that founds six capgnawers founds up to six, near glowcaps.** The
    /// capgnawer's founding site is at its food, and its food is the glowcap's mycelium
    /// (MYC-SWITCH: founded by rule 9, never a stand), so every placed body stands within two
    /// cells of a face holding edible mycelium. The other lineages are switched off so the
    /// count is its own.
    #[test]
    fn a_preset_capgnawer_count_founds_up_to_six_near_glowcaps() {
        let file: toml::Table = r#"
            [fauna.founders.littershredder]
            founding_count = 0
            [fauna.founders.frondgrazer]
            founding_count = 0
            [fauna.founders.lanternjaw]
            founding_count = 0
            [fauna.founders.capgnawer]
            founding_count = 6
        "#
        .parse()
        .unwrap();
        let params = crate::params::Params::resolve(&crate::params::Layers {
            file: Some(file),
            ..Default::default()
        })
        .unwrap();
        let counts = params.fauna.founder_counts();
        assert_eq!(counts[Founder::Capgnawer.index()], 6, "the preset's count is honoured");
        assert_eq!(counts[Founder::Loftstrider.index()], 0, "an unnamed lineage keeps its 0");
        let mut world = crate::scene::authored(config());
        // This checks capgnawer placement, with food held through the pre-roll;
        // sun survival is tested independently on lit and roofed fixtures.
        let mut flora_config = cubarium_voxel_flora::FloraConfig::default();
        flora_config.glowcap.sun_cap_loss_per_s = 0.0;
        flora_config.glowcap.sun_mycelium_loss_per_s = 0.0;
        let mut flora = Flora::new(flora_config);
        let mut fauna = Fauna::new(at_founding(params.fauna.clone()));
        let pre = pre_roll(&mut world, true);
        // The authored scene's own dark faces all sit in a 13-face pocket the capgnawer's
        // founding faces (crag fix 2: the largest walkable component) exclude. Lay two logs
        // in that component first, so rule 9 founds networks a founder can reach.
        {
            let gnawer = *params.fauna.founder(Founder::Capgnawer);
            let margin = params.fauna.founding.clearance_margin_m;
            let faces = cubarium_voxel_fauna::founding_faces(&world.view(), &gnawer, margin);
            let sc = flora.config().species(Species::Glowcap).clone();
            let log = flora.config().founder_log_organic;
            let mut stocked: Vec<Site> = Vec::new();
            for f in faces {
                if stocked.len() == 2 {
                    break;
                }
                let soil = world.view().material_at(i64::from(f.x), f.y, f.z) == Material::Soil;
                if !soil || stocked.iter().any(|s| s.x.abs_diff(f.x) < 8) {
                    continue;
                }
                let laid = flora.deposit(
                    f,
                    Deposit {
                        kind: DepositKind::DeadWood,
                        organic: log,
                        mineral: sc.n_tissue * log,
                        energy: sc.energy_density * log,
                    },
                );
                if laid {
                    stocked.push(f);
                }
            }
            assert_eq!(stocked.len(), 2, "two logs laid where a capgnawer walks");
        }
        let got = seed_pre_rolled(&mut world, &mut flora, &mut fauna, &pre, counts);
        let placed = got.founders[Founder::Capgnawer.index()];
        assert!((1..=6).contains(&placed), "up to the preset's six: {got:?}");
        assert_eq!(
            walkers(&got),
            placed,
            "nothing else was founded: {got:?}"
        );

        let fv = flora.view();
        let width = i64::from(world.config().width);
        assert!(fv.stands.iter().all(|s| s.species != Species::Glowcap), "no glowcap stand is founded");
        let caps: Vec<Site> = fv
            .ground
            .iter()
            .filter(|g| fv.edible_ground_mycelium(g) > 0.0)
            .map(|g| g.site)
            .collect();
        assert!(!caps.is_empty(), "the authored scene founds glowcap mycelium");
        let gnawers: Vec<_> = fauna
            .view()
            .animals
            .iter()
            .filter(|a| a.founder == Some(Founder::Capgnawer))
            .map(|a| a.site)
            .collect();
        assert_eq!(gnawers.len(), placed);
        for g in gnawers {
            let near = caps.iter().any(|c| {
                let dx = (i64::from(g.x) - i64::from(c.x)).rem_euclid(width);
                let dx = dx.min(width - dx);
                let dz = (i64::from(g.z) - i64::from(c.z)).abs();
                dx <= 2 && dz <= 2 && g.y.abs_diff(c.y) <= 2
            });
            assert!(near, "a capgnawer at {g:?} stands near glowcap mycelium: {caps:?}");
        }
    }

    /// Roster R2b: **film at founding is a flora knob, and the ripple-snail is founded on
    /// it.** With `seed_film_at_founding` false a founded world has no film, and a preset
    /// asking for eight snails places none and reports the shortfall. With it true the
    /// founding seeds the film
    /// (`Flora::seed_film`), and the same preset founds up to eight snails, every one on a
    /// face holding film. The other lineages are switched off so the count is its own.
    #[test]
    fn film_at_founding_is_a_knob_and_a_preset_of_eight_founds_snails_on_film() {
        let snail = Founder::RippleSnail;
        let resolve = |film: bool| {
            let file: toml::Table = format!(
                r#"
                [flora]
                seed_film_at_founding = {film}
                [fauna.founders.littershredder]
                founding_count = 0
                [fauna.founders.frondgrazer]
                founding_count = 0
                [fauna.founders.lanternjaw]
                founding_count = 0
                [fauna.founders."ripple-snail"]
                founding_count = 8
            "#
            )
            .parse()
            .unwrap();
            crate::params::Params::resolve(&crate::params::Layers {
                file: Some(file),
                ..Default::default()
            })
            .unwrap()
        };

        // Off: no film, no snail, the shortfall reported.
        let params = resolve(false);
        assert!(!params.flora.seed_film_at_founding);
        assert_eq!(params.fauna.founder_counts()[snail.index()], 8, "the preset's count");
        let mut world = crate::scene::authored(config());
        let mut flora = Flora::new(params.flora.clone());
        let mut fauna = Fauna::new(at_founding(params.fauna.clone()));
        let got = seed(&mut world, &mut flora, &mut fauna);
        assert_eq!(flora.view().film_sites().count(), 0, "no film without the knob");
        assert_eq!(got.founders[snail.index()], 0, "no film, no snail: {got:?}");
        assert_eq!(got.shortfall[snail.index()], 8, "the shortfall is reported: {got:?}");
        // The fixture is not vacuous: the founded world has wet-eligible faces.
        let mut probe = Flora::new(params.flora.clone());
        assert!(probe.seed_film(&world) > 0, "the authored scene has film-eligible faces");

        // On: film seeded, and the snails stand on it.
        let params = resolve(true);
        assert!(params.flora.seed_film_at_founding, "the preset sets the knob");
        let mut world = crate::scene::authored(config());
        let mut flora = Flora::new(params.flora.clone());
        let mut fauna = Fauna::new(at_founding(params.fauna.clone()));
        let got = seed(&mut world, &mut flora, &mut fauna);
        let fv = flora.view();
        assert!(fv.film_sites().count() > 0, "the founding seeded film");
        assert!(fv.ledger.film_seeded > 0.0, "booked as seeded");
        let placed = got.founders[snail.index()];
        assert!((1..=8).contains(&placed), "up to the preset's eight: {got:?}");
        assert_eq!(got.shortfall[snail.index()], 8 - placed);
        assert_eq!(walkers(&got), placed, "nothing else: {got:?}");
        let snails: Vec<Site> = fauna
            .view()
            .animals
            .iter()
            .filter(|a| a.founder == Some(snail))
            .map(|a| a.site)
            .collect();
        assert_eq!(snails.len(), placed);
        for s in snails {
            assert!(fv.film_at(s) > 0.0, "a snail at {s:?} stands on film");
        }
    }

    /// F1 (the roster brief's "F1 overrides"): **a preset of six bellwings founds up to six,
    /// perched within reach of nectar.** Bellwings are seeded
    /// at world start only where the startup acceptance finds nectar sources in reach: every
    /// placed body is a perched flyer within its fan's 4 m (horizontally, on the ring) of a
    /// bloomcrown past its seedling profile or of a latticevine-covered face. The other
    /// lineages are switched off so the count is its own.
    #[test]
    fn a_preset_of_six_bellwings_founds_them_perched_near_nectar() {
        let bw = Founder::Bellwing;
        let file: toml::Table = r#"
            [fauna.founders.littershredder]
            founding_count = 0
            [fauna.founders.frondgrazer]
            founding_count = 0
            [fauna.founders.lanternjaw]
            founding_count = 0
            [fauna.founders.bellwing]
            founding_count = 6
        "#
        .parse()
        .unwrap();
        let params = crate::params::Params::resolve(&crate::params::Layers {
            file: Some(file),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(params.fauna.founder_counts()[bw.index()], 6, "the preset's count is honoured");
        let mut world = crate::scene::authored(config());
        let mut flora = Flora::new(Default::default());
        let mut fauna = Fauna::new(at_founding(params.fauna.clone()));
        let got = seed(&mut world, &mut flora, &mut fauna);
        let placed = got.founders[bw.index()];
        assert!((1..=6).contains(&placed), "up to the preset's six: {got:?}");
        assert_eq!(walkers(&got), placed, "nothing else: {got:?}");

        let fv = flora.view();
        let v = world.config().voxel_m;
        let ring = f64::from(world.config().width) * v;
        let mut sources: Vec<(f64, f64)> = fv
            .stands
            .iter()
            .filter(|s| s.species == Species::Bloomcrown && s.profile_stage >= 1)
            .map(|s| ((f64::from(s.site.x) + 0.5) * v, (f64::from(s.site.z) + 0.5) * v))
            .collect();
        sources.extend(
            fv.cover
                .faces()
                .iter()
                .map(|c| ((f64::from(c.face.x) + 0.5) * v, (f64::from(c.face.z) + 0.5) * v)),
        );
        assert!(!sources.is_empty(), "the authored scene has nectar sources");
        let bellwings: Vec<_> = fauna
            .view()
            .animals
            .iter()
            .filter(|a| a.founder == Some(bw))
            .copied()
            .collect();
        assert_eq!(bellwings.len(), placed);
        for a in bellwings {
            assert_eq!(
                a.mobility.mode,
                cubarium_voxel_fauna::MobilityMode::Perched,
                "a founded flyer is perched: {a:?}"
            );
            let near = sources.iter().any(|&(sx, sz)| {
                let dx = (a.pose.x - sx).rem_euclid(ring);
                let dx = dx.min(ring - dx);
                (dx * dx + (a.pose.z - sz).powi(2)).sqrt() <= 4.0
            });
            assert!(near, "a bellwing at {:?} is within 4 m of nectar", a.site);
        }
    }

    /// F3 (Brief F3, "Founding"): **a preset of four seedporters founds up to four, at
    /// food — near a fruiting lanternberry or a latticevine-covered face.** The seedporter eats fruit only; every placed body stands within 4 m
    /// (horizontally, on the ring) of a lanternberry past its seedling profile or of a
    /// latticevine-covered face. The other lineages are switched off so the count is its
    /// own.
    #[test]
    fn a_preset_of_four_seedporters_founds_them_near_lanternberry_and_latticevine() {
        let sp = Founder::Seedporter;
        let file: toml::Table = r#"
            [fauna.founders.littershredder]
            founding_count = 0
            [fauna.founders.frondgrazer]
            founding_count = 0
            [fauna.founders.lanternjaw]
            founding_count = 0
            [fauna.founders.seedporter]
            founding_count = 4
            catch_bellwings = false
            diet = ["fruit"]
        "#
        .parse()
        .unwrap();
        let params = crate::params::Params::resolve(&crate::params::Layers {
            file: Some(file),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(params.fauna.founder_counts()[sp.index()], 4, "the preset's count is honoured");
        assert_eq!(
            params.fauna.founder(sp).diet,
            cubarium_voxel_fauna::Diet::only(cubarium_voxel_fauna::Food::Fruit),
            "a fruit eater"
        );
        let mut world = crate::scene::authored(config());
        let mut flora = Flora::new(Default::default());
        let mut fauna = Fauna::new(at_founding(params.fauna.clone()));
        let got = seed(&mut world, &mut flora, &mut fauna);
        let placed = got.founders[sp.index()];
        assert!((1..=4).contains(&placed), "up to the preset's four: {got:?}");
        assert_eq!(walkers(&got), placed, "nothing else: {got:?}");

        let fv = flora.view();
        let v = world.config().voxel_m;
        let ring = f64::from(world.config().width) * v;
        let mut sources: Vec<(f64, f64)> = fv
            .stands
            .iter()
            .filter(|s| s.species == Species::Lanternberry && s.profile_stage >= 1)
            .map(|s| ((f64::from(s.site.x) + 0.5) * v, (f64::from(s.site.z) + 0.5) * v))
            .collect();
        sources.extend(
            fv.cover
                .faces()
                .iter()
                .map(|c| ((f64::from(c.face.x) + 0.5) * v, (f64::from(c.face.z) + 0.5) * v)),
        );
        assert!(!sources.is_empty(), "the authored scene has fruit sources");
        let porters: Vec<_> = fauna
            .view()
            .animals
            .iter()
            .filter(|a| a.founder == Some(sp))
            .copied()
            .collect();
        assert_eq!(porters.len(), placed);
        for a in porters {
            let near = sources.iter().any(|&(sx, sz)| {
                let dx = (a.pose.x - sx).rem_euclid(ring);
                let dx = dx.min(ring - dx);
                (dx * dx + (a.pose.z - sz).powi(2)).sqrt() <= 4.0
            });
            assert!(near, "a seedporter at {:?} is within 4 m of fruit", a.site);
        }
    }

    /// R3: whether `site` is a **covered** den face — solid within `cover_m` over the top
    /// of its support cell (the test's own reading of Brief R3's "solid within
    /// `den_cover_m` overhead").
    fn covered(world: &World, site: Site, cover_m: f64) -> bool {
        let view = world.view();
        let v = view.config.voxel_m;
        (site.y + 1..view.config.height).any(|y| {
            f64::from(y - site.y - 1) * v <= cover_m
                && view.material_at(i64::from(site.x), y, site.z) != Material::Air
        })
    }

    /// R3: the ring distance from a body to a den face's column centre, metres.
    fn from_den(world: &World, a: &cubarium_voxel_fauna::Animal, den: Site) -> f64 {
        let v = world.config().voxel_m;
        let ring = f64::from(world.config().width) * v;
        let (cx, cz) = ((f64::from(den.x) + 0.5) * v, (f64::from(den.z) + 0.5) * v);
        let dx = (a.pose.x - cx).rem_euclid(ring);
        let dx = dx.min(ring - dx);
        (dx * dx + (a.pose.z - cz).powi(2)).sqrt()
    }

    /// R3: what a world founded one pack with — the pack, its den on the route graph's
    /// founding component (PIT) and covered when such a face is covered, `pack_size`
    /// choristers all of it, none a pup, one of them its breeder, each within
    /// `den_radius_m` of the den.
    fn assert_one_founded_pack(world: &World, fauna: &Fauna) {
        let c = Founder::Chorister;
        let table = fauna.config().founder(c).pack.expect("a pack lineage");
        let read = cubarium_voxel_fauna::social::groups(fauna);
        assert_eq!(read.groups.len(), 1, "{read:?}");
        let pack = &read.groups[0];
        let den = fauna.den_of(pack.label).expect("a remembered den");
        let found = cubarium_voxel_fauna::founding_faces(&world.view(), fauna.config().founder(c), fauna.config().founding.clearance_margin_m);
        assert!(found.contains(&den), "the den {:?} is on the route graph", den);
        if found.iter().any(|&f| covered(world, f, table.den_cover_m)) {
            assert!(
                covered(world, den, table.den_cover_m),
                "the den {:?} has solid within {} m over it",
                den,
                table.den_cover_m
            );
        }
        let members: Vec<_> = fauna
            .view()
            .animals
            .iter()
            .filter(|a| a.founder == Some(c))
            .copied()
            .collect();
        assert_eq!(members.len(), table.pack_size, "pack_size choristers");
        for a in &members {
            assert!(pack.grown.contains(&a.id));
            assert_eq!(fauna.den_of(a.id), Some(den));
            assert!(!cubarium_voxel_fauna::social::dependent(fauna.config(), a));
            let d = from_den(world, a, den);
            assert!(d <= table.den_radius_m, "#{} is {d} m from its den", a.id);
        }
        assert_eq!(pack.pairs.len(), 1);
    }

    #[test]
    fn arriving_group_clears_the_den_remembered_by_a_loner() {
        let world = plain(96, 24);
        let mut flora = Flora::new(Default::default());
        let founder = Founder::Chorister;
        let mut config = cubarium_voxel_fauna::FaunaConfig::default();
        let spacing = 4.0;
        config.founders[founder.index()].social.as_mut().unwrap().found_den_spacing_m = spacing;
        let mut fauna = Fauna::new(config);
        let den = Site { x: 6, y: 2, z: 12 };
        let resident = fauna.found_group(&world, den, founder, StartingStores::FULL, 0.0, 1)[0];
        for x in [8, 32, 60, 80] {
            introduce(&mut fauna, &world, Founder::Browser, Site { x, y: 2, z: 12 });
        }
        // Advance the fauna clock while keeping the founding fixture intact.
        fauna.step(&world, &mut flora);
        let n = arrive(&world, &mut flora, &mut fauna, founder, 1);
        let social = cubarium_voxel_fauna::social::groups(&fauna);
        assert_eq!(social.loners, [resident]);
        assert_eq!(social.pairs(), 1);
        let newcomers = &social.groups[0].grown;
        assert_eq!(newcomers.len(), n);
        // VH-PAIR: the arriving group is the table's `arrival_size` (the mated pair), no longer
        // a whole pack; what the test protects is the den below.
        let arriving = fauna.config().founder(founder).pack.expect("a pack table").arrival_bodies();
        assert_eq!(n, arriving);
        assert!(n >= 2, "a group, not a loner");
        let new_den = fauna.den_of(newcomers[0]).unwrap();
        assert!(newcomers.iter().all(|&id| fauna.den_of(id) == Some(new_den)));
        let c = world.config();
        let center = |s| cubarium_voxel_fauna::pack_centre(s, c.voxel_m);
        let (dx, dz) = c.wrap_m().delta(center(den), center(new_den));
        assert!(dx.hypot(dz) >= spacing, "{den:?} -> {new_den:?}");
    }

    /// R3 (Brief R3, "Founding"): **a preset of one chorister pack founds `pack_size`
    /// choristers with one pack id and a breeder, the den on the route graph (covered where a
    /// face of it is: the authored scene's covered faces are all off it, PIT).** The authored scene, the other lineages at their defaults (the prey are
    /// there).
    #[test]
    fn a_preset_of_one_chorister_pack_founds_a_pack_on_a_covered_den() {
        let c = Founder::Chorister;
        let code = cubarium_voxel_fauna::FaunaConfig::default();
        let cover = code.founder(c).pack.expect("a pack lineage").den_cover_m;
        {
            let world = crate::scene::authored(config());
            let faces = support_sites(&world);
            assert!(
                faces.iter().any(|&f| covered(&world, f, cover)),
                "the fixture: the authored scene has a covered face"
            );
            let (_, _, fauna, _) = seeded(world);
            assert!(cubarium_voxel_fauna::social::groups(&fauna).groups.is_empty(), "no pack by default");
            assert!(
                fauna.view().animals.iter().all(|a| a.founder != Some(c)),
                "no chorister by default"
            );
        }
        assert_eq!(code.founder(c).founding, cubarium_voxel_fauna::Founding::Pack);
        let file: toml::Table = r#"
            [fauna.founders.chorister]
            founding_count = 1
        "#
        .parse()
        .unwrap();
        let params = crate::params::Params::resolve(&crate::params::Layers {
            file: Some(file),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(params.fauna.founder_counts()[c.index()], 1, "the preset's one pack");
        let mut world = crate::scene::authored(config());
        let mut flora = Flora::new(Default::default());
        let mut fauna = Fauna::new(at_founding(params.fauna.clone()));
        let got = seed(&mut world, &mut flora, &mut fauna);
        let size = fauna.config().founder(c).pack.expect("a pack lineage").pack_size;
        assert_eq!(got.founders[c.index()], size, "bodies founded: {got:?}");
        assert_eq!(got.shortfall[c.index()], 0, "no shortfall: {got:?}");
        assert_one_founded_pack(&world, &fauna);
    }

    /// R3 (Brief R3, "`--introduce chorister:N` introduces N packs"): on a plain with
    /// grazers and one rock roof 1 m over the ground, [`introduce_packs`] founds the asked
    /// pack on a covered den under the roof, with `pack_size` adults and a breeder, each
    /// driven by its lineage's heuristic.
    #[test]
    fn introduce_packs_founds_a_pack_on_a_covered_den() {
        let mut world = plain(64, 12);
        // A roof slab over x = 40..=51, the whole depth, at y = 7 (1 m of air over the
        // y = 2 support faces).
        for z in 0..12 {
            for x in 40..=51 {
                world.apply(cubarium_voxel::Command::SetMaterial {
                    x,
                    y: 7,
                    z,
                    material: Material::Rock,
                });
            }
        }
        let flora = Flora::new(Default::default());
        let mut fauna = Fauna::new(cubarium_voxel_fauna::FaunaConfig::default());
        install_heuristics(&mut fauna);
        for x in [8, 16, 24] {
            introduce(&mut fauna, &world, Founder::Browser, Site { x, y: 2, z: 6 });
        }
        let ids = introduce_packs(&world, &flora, &mut fauna, Founder::Chorister, 1)
            .expect("a pack is introduced");
        assert_eq!(ids.len(), 1, "one pack id");
        assert_eq!(cubarium_voxel_fauna::social::groups(&fauna).groups[0].label, ids[0]);
        assert_one_founded_pack(&world, &fauna);
        let ids: Vec<u64> = fauna
            .view()
            .animals
            .iter()
            .filter(|a| a.founder == Some(Founder::Chorister))
            .map(|a| a.id)
            .collect();
        for id in ids {
            assert!(fauna.take_controller(id).is_some(), "#{id} is driven");
        }
    }

    /// A layer read back from its bytes has bodies but no controllers (they are not
    /// saved); `reinstall_heuristics` puts one back on every founder body.
    #[test]
    fn a_loaded_layer_gets_a_controller_back_on_every_founder_body() {
        let (_, _, fauna, seeded) = seeded(crate::scene::authored(config()));
        assert!(seeded.animals() > 0);
        let mut loaded = Fauna::load(&fauna.save()).expect("the layer round-trips");
        let ids: Vec<u64> = loaded
            .view()
            .animals
            .iter()
            .filter(|a| a.founder.is_some())
            .map(|a| a.id)
            .collect();
        assert!(!ids.is_empty());
        assert!(
            loaded.clone().take_controller(ids[0]).is_none(),
            "a loaded body has no controller"
        );
        reinstall_heuristics(&mut loaded);
        for id in ids {
            assert!(loaded.take_controller(id).is_some(), "body {id} is driven");
        }
    }

    /// **Both founder lineages eat in the seeded habitat.** The bodies are the seeder's
    /// own — hungry, on the faces it chose, driven by the heuristics it installed — and
    /// they run through the live schedule with the live litter field, which is what the
    /// ambient run does. The evidence for a bite is the founder's own `Self`
    /// `assimilated_intake` channel: the prior interval's assimilated organic matter,
    /// read out of the packet the controller was handed. Nothing fixture-side reaches
    /// it, and nothing here reads a site or a stock.
    #[test]
    fn both_founder_kinds_take_a_bite_in_the_first_ten_seconds() {
        use cubarium_voxel_fauna::{Response, Senses};
        use crate::{Sim, SimConfig};
        use std::sync::{Arc, Mutex};

        /// Passes the packet through untouched and remembers the largest intake channel
        /// it ever carried.
        struct Watched {
            inner: Box<dyn Controller>,
            intake: usize,
            best: Arc<Mutex<f64>>,
        }
        impl Controller for Watched {
            fn drive(&mut self, o: &[f64]) -> Response {
                let mut best = self.best.lock().expect("the sink");
                *best = best.max(o[self.intake]);
                drop(best);
                self.inner.drive(o)
            }
            fn reset(&mut self) {
                self.inner.reset();
            }
        }

        // Founders past the wake line, so both kinds forage at the layout's hour: since
        // night survival 1a a founder arrives full and the nocturnal shredder would sleep
        // through a daytime start (with the old half reserve it sat on the old 0.5 line).
        let (world, flora, mut fauna, seeded) = {
            let mut world = crate::scene::authored(config());
            let mut flora = Flora::new(Default::default());
            let mut fc = cubarium_voxel_fauna::FaunaConfig::placeholder();
            fc.founding.arrival_reserve = 0.05;
            let mut fauna = Fauna::new(at_founding(fc));
            let summary = seed(&mut world, &mut flora, &mut fauna);
            (world, flora, fauna, summary)
        };
        // One watcher per founder kind, wrapped around the controller the seeder
        // installed, so the heuristic under test is the one the habitat ships.
        let best: [Arc<Mutex<f64>>; Founder::COUNT] = std::array::from_fn(|_| Arc::default());
        let bodies: Vec<(u64, Founder)> = fauna
            .view()
            .animals
            .iter()
            .filter_map(|a| a.founder.map(|f| (a.id, f)))
            .collect();
        assert_eq!(bodies.len(), seeded.animals(), "every animal is a founder");
        for (id, founder) in bodies {
            // A tree-guard colony (COLONY C3, founded per host) is no forager of the shared
            // controller stage: its own phase drives it and its schema opens with its own
            // `SelfColony`.
            if founder == Founder::Colony {
                continue;
            }
            let intake = founder
                .manifest()
                .modules
                .iter()
                .find(|m| m.name == "Self")
                .expect("every schema opens with Self")
                .offset
                + 4;
            let inner = fauna.take_controller(id).expect("the seeder installed one");
            assert!(fauna.set_controller(
                id,
                Box::new(Watched {
                    inner,
                    intake,
                    best: Arc::clone(&best[founder.index()]),
                }),
            ));
        }

        let mut senses = Senses::new();
        senses.settle(&world.view(), &flora.view());
        let mut sim = Sim::new(world, flora, fauna, SimConfig::with_threads(1), Some(senses));
        for _ in 0..200 {
            sim.step();
        }
        for founder in [Founder::Blind, Founder::Browser] {
            let seen = *best[founder.index()].lock().expect("the sink");
            assert!(
                seen > 0.0,
                "no {} reported any assimilated intake in 200 ticks",
                founder.name()
            );
        }
    }

    /// A few coupled ticks, the fast-iteration bar: the seeded founders stand, the layers
    /// step, and the two ledgers stay closed. Not a study, and deliberately not long.
    ///
    /// Run on the hand-built fixture **and** on the shipped `default` landscape, which is
    /// what `cubarium voxel` with no TOML now generates: a habitat whose founders came off
    /// support faces and hollow floors has to step as cleanly as one off a skyline.
    #[test]
    fn the_seeded_habitat_steps_with_closed_ledgers() {
        steps_with_closed_ledgers(crate::scene::authored(config()));
    }

    #[test]
    fn the_staged_default_habitat_steps_with_closed_ledgers() {
        // The `default` recipe on a short ring: benches, grottos, a water inventory and
        // the closed cycle, at a sixteenth of the shipped ring's settle cost. Which ring
        // the ambient run builds is `the_config_defaults_are_the_documented_ones`'s
        // business; this one asks whether a habitat seeded off support faces steps with
        // its books closed.
        //
        // The opening shower is shortened to a few seconds so the pre-roll fits; the
        // ledgers are what is being asked, through the shower, the drain and the seeding.
        let preset = cubarium_voxel::Preset::find("default").unwrap();
        let mut config = Config {
            seed: 1,
            width: 48,
            landform: cubarium_voxel::Landform::Staged(preset.recipe),
            ..preset.config()
        };
        config.climate.opening_min_s = 1.0;
        // The staged presets start with most of their water aloft (RH ~20 against this
        // climate's 3 % sky), which forces storms for hours; a sky that holds it keeps the
        // pre-roll to its opening shower: at RH ~0.4 it ends after its one-second minimum.
        // The ledgers are the question, not the weather.
        config.climate.capacity_share = 1.5;
        let world = World::new(config);
        assert!(world.config().closed_water_budget, "a closed cycle");
        steps_with_closed_ledgers(world);
    }

    fn steps_with_closed_ledgers(world: World) {
        let (mut world, mut flora, mut fauna, seeded) = seeded(world);
        assert!(seeded.stands > 0, "a habitat with plants in it: {seeded:?}");
        if world.config().closed_water_budget && world.config().founding.water_preroll == WaterPreroll::Simulate {
            assert!(seeded.pre_roll.opening_shower, "{:?}", seeded.pre_roll);
        }
        let water = world.view().total_residual();
        let scale = world.view().total_water_m3().max(1.0);
        assert!(
            water.abs() < 1e-9 * scale,
            "water residual {water:e} through the pre-roll and the seeding"
        );
        let before: Vec<(u64, Species)> = flora
            .view()
            .stands
            .iter()
            .map(|s| (s.id, s.species))
            .collect();
        for _ in 0..40 {
            world.step();
            flora.step(&mut world);
            fauna.step(&world, &mut flora);
        }
        let fv = flora.view();
        let av = fauna.view();
        let now: std::collections::BTreeSet<u64> = fv.stands.iter().map(|s| s.id).collect();
        let died: Vec<(u64, &str)> = before
            .iter()
            .filter(|(id, _)| !now.contains(id))
            .map(|(id, sp)| (*id, sp.name()))
            .collect();
        assert!(
            fv.stands.len() == seeded.stands,
            "seeded founder(s) {died:?} died in the first two settled seconds; stands {} of {}",
            fv.stands.len(),
            seeded.stands
        );
        for (got, expected) in [
            (fv.organic() - fv.ledger.expected_organic(), "organic"),
            (fv.mineral() - fv.ledger.expected_mineral(), "mineral"),
            (fv.energy() - fv.ledger.expected_energy(), "energy"),
        ] {
            assert!(got.abs() < 1e-6, "flora {expected} residual {got:e}");
        }
        for (got, expected) in [
            (av.organic() - av.ledger.expected_organic(), "organic"),
            (av.mineral() - av.ledger.expected_mineral(), "mineral"),
            (av.energy() - av.ledger.expected_energy(), "energy"),
        ] {
            assert!(got.abs() < 1e-9, "fauna {expected} residual {got:e}");
        }
        let water = world.view().total_residual();
        let scale = world.view().total_water_m3().max(1.0);
        assert!(
            water.abs() < 1e-9 * scale,
            "water residual {water:e} after 40 ticks"
        );
    }

    /// **The books close with the animal step split four ways** (FAUNA-PAR): the seeded
    /// habitat, stepped a few hundred ticks with four threads (the controller stage's
    /// grids, observations and controllers on the compute pool), keeps the plant and
    /// animal ledgers and the water closed, and its founders are driven throughout.
    #[test]
    fn the_seeded_habitat_conserves_with_the_animal_step_on_four_threads() {
        let (world, flora, fauna, seeded) = seeded(crate::scene::authored(config()));
        assert!(seeded.animals() > 0, "{seeded:?}");
        let mut senses = cubarium_voxel_fauna::Senses::with_cue(fauna.config().cue);
        senses.settle(&world.view(), &flora.view());
        let mut sim = crate::Sim::new(world, flora, fauna, crate::SimConfig::with_threads(4), Some(senses));
        for _ in 0..300 {
            sim.step();
        }
        let (world, flora, fauna) = sim.layers();
        let (fv, av) = (flora.view(), fauna.view());
        assert!(
            av.animals.iter().any(|a| a.founder_state.held != cubarium_voxel_fauna::Actions::REST),
            "no body holds a chosen action"
        );
        for (got, what) in [
            (fv.organic() - fv.ledger.expected_organic(), "organic"),
            (fv.mineral() - fv.ledger.expected_mineral(), "mineral"),
            (fv.energy() - fv.ledger.expected_energy(), "energy"),
        ] {
            assert!(got.abs() < 1e-6, "flora {what} residual {got:e}");
        }
        for (got, what) in [
            (av.organic() - av.ledger.expected_organic(), "organic"),
            (av.mineral() - av.ledger.expected_mineral(), "mineral"),
            (av.energy() - av.ledger.expected_energy(), "energy"),
        ] {
            assert!(got.abs() < 1e-9, "fauna {what} residual {got:e}");
        }
        let water = world.view().total_residual();
        let scale = world.view().total_water_m3().max(1.0);
        assert!(water.abs() < 1e-9 * scale, "water residual {water:e} after 300 ticks");
    }

    /// **The food check counts edible foliage** (seeder-sites item 2): a browser's
    /// component holds what its mouths could take — each reached layer's
    /// [`StandLayer::edible`], above the grazing floor — and not the refuge under it,
    /// which no bite can reach.
    #[test]
    fn the_browser_food_check_counts_edible_foliage_not_the_refuge() {
        let world = plain(24, 6);
        let mut flora = Flora::new(cubarium_voxel_flora::FloraConfig::for_voxel_size(0.25));
        plant(&mut flora, &world, 6, 3, Species::Bloomcrown, 0.85);
        plant(&mut flora, &world, 16, 3, Species::Bloomcrown, 0.85);
        let fauna = Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder());
        let phys = *fauna.config().founder(Founder::Browser);
        let (map, food) = lineage_food(&world.view(), &flora.view(), &phys, Founder::Browser);
        let diet = fauna.config().founder(Founder::Browser).diet;
        let (fv, view) = (flora.view(), world.view());
        let (mut edible, mut stock) = (0.0, 0.0);
        for stand in fv.stands.iter() {
            for layer in fv.layers(stand) {
                if !map.faces_reaching_layer(&fv, &view, stand, &layer, diet).is_empty() {
                    edible += layer.edible();
                    stock += layer.stock;
                }
            }
        }
        assert!(edible > 0.0 && edible < stock, "the fixture needs a refuge: {edible} of {stock}");
        let counted: f64 = food.values().map(|f| f.stock).sum();
        assert!(
            (counted - edible).abs() < 1e-12,
            "the food check counted {counted}: edible {edible}, stock {stock}"
        );
    }

    /// A 16 × 4 soil block at 0.25 m, faces at `y = 6`, with a **lake** — the lowest
    /// standing water, `x` 2..=4, its floor at `y = 2` and water to the brim — and a
    /// **puddle** well above it, `x` 10..=11, floor at `y = 5` and one cell of water.
    fn lake_and_puddle() -> World {
        let cfg = Config {
            width: 16,
            height: 12,
            depth: 4,
            ..Config::default()
        };
        let mut world = World::empty(cfg.clone());
        for z in 0..cfg.depth {
            for x in 0..cfg.width as i64 {
                let top = match x {
                    2..=4 => 2,
                    10..=11 => 5,
                    _ => 6,
                };
                for y in 1..=top {
                    world.apply(cubarium_voxel::Command::SetMaterial {
                        x,
                        y,
                        z,
                        material: Material::Soil,
                    });
                }
                for y in top + 1..=6 {
                    let v = world.config().voxel_volume();
                    world.apply(cubarium_voxel::Command::AddWater {
                        x,
                        y,
                        z,
                        volume_m3: v,
                    });
                }
            }
        }
        world
    }

    /// **Siphonreed sites are lake margins** (seeder-sites item 1): the bank of the lake
    /// is a margin; the bank of a puddle above it — standing water that drains — is not,
    /// though the reed's own standing-water gate reads water beside both.
    #[test]
    fn the_lake_bank_is_a_margin_and_a_puddle_bank_is_not() {
        let world = lake_and_puddle();
        let lake = lake_cells(&world);
        let view = world.view();
        let reed = cubarium_voxel_flora::FloraConfig::for_voxel_size(0.25)
            .species(Species::Siphonreed)
            .clone();
        let lake_bank = Site { x: 5, y: 6, z: 1 };
        let puddle_bank = Site { x: 9, y: 6, z: 1 };
        for bank in [lake_bank, puddle_bank] {
            let g = cubarium_voxel_flora::establishment_gates(&view, bank, &reed);
            assert!(g.standing_ok, "{bank:?} has water beside it: {g:?}");
        }
        assert!(lake_margin(&view, &lake, lake_bank));
        assert!(lake_margin(&view, &lake, Site { x: 3, y: 2, z: 1 }), "the lake floor");
        assert!(!lake_margin(&view, &lake, puddle_bank), "a puddle is not the lake");
        assert!(!lake_margin(&view, &lake, Site { x: 13, y: 6, z: 1 }), "dry ground");
    }

    /// The audit round's mass scale: a lineage built `mass_scale` times heavier is
    /// founded against a x1 body's upkeep, so the founders go to the same faces at every
    /// scale and the run, not the founding gate, says whether regrowth feeds them. The
    /// upkeep it really pays is still the heavy one.
    #[test]
    fn a_heavier_lineage_is_founded_against_a_x1_bodys_upkeep() {
        let world = plain(24, 6);
        let mut flora = Flora::new(cubarium_voxel_flora::FloraConfig::for_voxel_size(0.25));
        plant(&mut flora, &world, 6, 3, Species::Bloomcrown, 0.85);
        let light = *Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder())
            .config()
            .founder(Founder::Browser);
        let mut config = cubarium_voxel_fauna::FaunaConfig::placeholder();
        {
            let heavy = &mut config.founders[Founder::Browser.index()];
            let c = &mut heavy.core;
            for v in [
                &mut c.body_max,
                &mut c.body_min,
                &mut c.birth_body,
                &mut c.birth_cost,
                &mut c.reproduction.surplus_floor,
                &mut c.growth_max_per_s,
            ] {
                *v *= 100.0;
            }
            heavy.mass_scale = 100.0;
        }
        config.validate().expect("a heavy config validates");
        let heavy = config.founders[Founder::Browser.index()];
        assert!((upkeep_per_hour(&heavy) - 100.0 * upkeep_per_hour(&light)).abs() < 1e-9);
        assert!((founding_upkeep_per_hour(&heavy) - upkeep_per_hour(&light)).abs() < 1e-12);
        assert_eq!(founding_upkeep_per_hour(&light), upkeep_per_hour(&light));

        let mut fauna = Fauna::new(config);
        introduce(&mut fauna, &world, Founder::Browser, Site { x: 6, y: 2, z: 3 });
        let at = accept(&world, &flora, &fauna, [0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(
            at.lineages[Founder::Browser.index()].accepted,
            "one heavy founder by a bloomcrown is founded as a light one would be: {at:?}"
        );
    }

    /// Founders arrive grown with the knob's reserve ([`founder_arrival`]; night survival,
    /// brief test 8): every founder's reserve is its cap × `founding.arrival_reserve`.
    #[test]
    fn a_seeded_founder_arrives_grown_with_the_knobs_reserve() {
        let world = plain(24, 6);
        let knob = cubarium_voxel_fauna::FoundingConfig::default().arrival_reserve;
        // COLONY C1: the colony is no walker (introduced only anchored, `Fauna::introduce_colony`).
        // RS-SEAMS: a counted lineage (the rimling) never arrives as a body.
        for founder in Founder::ALL.into_iter().filter(|f| *f != Founder::Colony && !FounderPhysiology::frozen(*f).counted()) {
            let mut fauna = Fauna::new(cubarium_voxel_fauna::FaunaConfig::default());
            install_heuristics(&mut fauna);
            let stores = founder_arrival(&fauna.config().founding);
            assert!(introduce_founder(&world, &mut fauna, founder, Site { x: 6, y: 2, z: 3 }, 0.0, stores));
            let a = fauna.view().animals[0];
            let sc = fauna.config().founder(founder).core;
            assert!((a.body - sc.body_max).abs() < 1e-12, "{founder:?}: grown");
            assert!(
                (a.reserve - knob * sc.reserve_of(sc.body_max)).abs() < 1e-12,
                "{founder:?}: reserve {} is the cap × the knob",
                a.reserve
            );
        }
        let arrival = founder_arrival(&cubarium_voxel_fauna::FoundingConfig::default());
        assert_eq!(arrival.body, 1.0);
        assert_eq!(arrival.reserve, knob);
    }

    /// Founders arrive fed (the founding fix, 2026-10-08): after [`arrive_fed`] every
    /// founder's stomach is `founding.arrival_stomach` × its capacity, whatever the knob
    /// says.
    #[test]
    fn a_seeded_founder_arrives_with_the_knobs_stomach() {
        let world = plain(24, 6);
        for share in [0.0, 0.5, 1.0] {
            // COLONY C1: the colony is no walker (introduced only anchored, `Fauna::introduce_colony`).
            // RS-SEAMS: a counted lineage (the rimling) never arrives as a body.
            for founder in Founder::ALL.into_iter().filter(|f| *f != Founder::Colony && !FounderPhysiology::frozen(*f).counted()) {
                let mut config = cubarium_voxel_fauna::FaunaConfig::default();
                config.founding.arrival_stomach = share;
                let mut fauna = Fauna::new(config);
                install_heuristics(&mut fauna);
                let stores = founder_arrival(&fauna.config().founding);
                assert!(introduce_founder(&world, &mut fauna, founder, Site { x: 6, y: 2, z: 3 }, 0.0, stores));
                arrive_fed(&mut fauna);
                let a = fauna.view().animals[0];
                let p = fauna.config().founder(founder);
                let want = if p.diet.foods().next().is_some() { share * p.gut.capacity(a.body) } else { 0.0 };
                assert!(
                    (a.stomach.organic() - want).abs() < 1e-12,
                    "{founder:?} at {share}: stomach {} want {want}",
                    a.stomach.organic()
                );
            }
        }
    }

    /// **PIT: a pack's den is on its route graph** (a den goes where the pack can come and
    /// go). The plain's only covered face is a pocket in a walled block, its column clear
    /// over the body's height but too narrow for its disc: off the lineage's route graph. A
    /// pack founded by the plain's one grazer gets its den on a face of the graph's founding
    /// component ([`cubarium_voxel_fauna::founding_faces`], the founding's own margin), not in
    /// the pocket. (The breeder took the pocket: a covered den the pack could not stand in,
    /// lived beside.)
    #[test]
    fn a_pack_den_is_on_its_route_graph() {
        let cfg = Config { width: 96, height: 24, depth: 24, voxel_m: 0.125, ..Config::default() };
        let top = 8u32;
        let mut world = World::empty(cfg.clone());
        let set = |w: &mut World, x: i64, y: u32, z: u32, material: Material| {
            w.apply(cubarium_voxel::Command::SetMaterial { x, y, z, material });
        };
        for z in 0..cfg.depth {
            for x in 0..i64::from(cfg.width) {
                for y in 1..=top {
                    set(&mut world, x, y, z, Material::Soil);
                }
            }
        }
        let mut fauna = Fauna::new(cubarium_voxel_fauna::FaunaConfig::default());
        let phys = *fauna.config().founder(Founder::Chorister);
        let room = phys.adult_body().headroom_voxels(cfg.voxel_m);
        // The block: three by three columns, a voxel over the body's headroom tall, its middle
        // column hollowed to the headroom under a one-voxel roof.
        let (bx, bz) = (16i64, 11u32);
        for dz in 0..3u32 {
            for dx in 0..3i64 {
                for y in top + 1..=top + room + 2 {
                    let hollow = dx == 1 && dz == 1 && y <= top + room + 1;
                    set(&mut world, bx - 1 + dx, y, bz - 1 + dz, if hollow { Material::Air } else { Material::Rock });
                }
            }
        }
        let pocket = Site { x: bx as u32, y: top, z: bz };
        let margin = fauna.config().founding.clearance_margin_m;
        let found = cubarium_voxel_fauna::founding_faces(&world.view(), &phys, margin);
        assert!(!found.contains(&pocket), "the pocket is off the route graph (the premise)");
        assert!(
            RouteMap::for_founder(&world.view(), &phys).faces.contains(&pocket),
            "the pocket is a face its column rule stands on (the premise)"
        );
        assert!(fauna.apply(
            &world,
            FaunaCommand::IntroduceFounderOnFace {
                site: Site { x: 40, y: top, z: 12 },
                founder: Founder::Browser,
                stores: StartingStores::FULL,
                heading_rad: 0.0,
            },
        ));
        let flora = Flora::new(cubarium_voxel_flora::FloraConfig::for_voxel_size(cfg.voxel_m));
        introduce_packs(&world, &flora, &mut fauna, Founder::Chorister, 1).expect("a pack is founded");
        let den = fauna.animals().iter().find_map(|a| fauna.den_of(a.id)).unwrap();
        assert!(found.contains(&den), "the den {den:?} is off the route graph");
    }

    /// Contract 5 (FOUNDING-TESTS, 2026-10-09): **founders stand where their food is
    /// reachable**, on a world made by the founding loop itself (pre-roll, placement on
    /// the settled world). Each walking founder stands in a component of the body-clear
    /// walking graph's labelling ([`judged_route_map`]) whose mouth-reachable food is above
    /// zero; each flyer perches within its cone range of nectar; each seedporter stands
    /// within its roost reach of fruit. Ranges are read from the config, never pinned.
    #[test]
    fn founders_from_the_founding_loop_stand_where_their_food_is_reachable() {
        // A short generated ring with a closed walking route, and a one-second shower.
        let mut recipe = cubarium_voxel::Recipe::DEFAULT;
        recipe.water.min_lake_m2 = 0.0;
        recipe.water.min_tier_pools = 0;
        let seed = 6;
        let mut cfg = Config {
            width: 64,
            height: 24,
            depth: 6,
            voxel_m: 0.25,
            seed,
            landform: cubarium_voxel::Landform::Staged(recipe),
            ..Config::default()
        };
        cfg.climate.opening_min_s = 1.0;
        let terrain = World::new(cfg.clone());
        let mut layers = crate::found::LayerConfig::new(&crate::params::Params::defaults(), cfg.voxel_m);
        // Counts at full scale on a small ring: the table's counts, not shrunk to zero.
        layers.fauna.founding.reference_land_m2 = 0.0;
        layers.fauna.founding.arrival.mode = cubarium_voxel_fauna::ArrivalMode::AtFounding;
        let mut counts = [0; Founder::COUNT];
        for (founder, n) in [
            (Founder::Blind, 2),
            (Founder::Browser, 2),
            (Founder::Bellwing, 2),
            (Founder::Seedporter, 2),
        ] {
            counts[founder.index()] = n;
        }
        // The placement rule is under test, not the acceptance bar: take the first try.
        let crate::found::TerrainFounding::Founded(founded) =
            crate::found::found_terrain_judged(terrain, seed, &layers, counts, 1, &(), |_| true)
        else {
            panic!("the ring is founded");
        };
        let (world, flora, fauna) = (&founded.world, &founded.flora, &founded.fauna);
        let (view, fv) = (world.view(), flora.view());
        let v = cfg.voxel_m;
        let ring = f64::from(cfg.width) * v;
        let within = |site: Site, sources: &[(f64, f64)], reach: f64| {
            let (x, z) = ((f64::from(site.x) + 0.5) * v, (f64::from(site.z) + 0.5) * v);
            sources.iter().any(|&(sx, sz)| {
                let dx = (x - sx).rem_euclid(ring);
                let dx = dx.min(ring - dx);
                (dx * dx + (z - sz).powi(2)).sqrt() <= reach + 1e-9
            })
        };
        for founder in Founder::ALL.into_iter().filter(|f| counts[f.index()] > 0) {
            let phys = *fauna.config().founder(founder);
            let bodies: Vec<Site> = fauna
                .view()
                .animals
                .iter()
                .filter(|a| a.founder == Some(founder))
                .map(|a| a.site)
                .collect();
            assert!(
                !bodies.is_empty(),
                "{founder:?}: placed none, so this proves nothing: {:?}",
                founded.seeded
            );
            if phys.founding_site == cubarium_voxel_fauna::FoundingSite::NearNectar {
                let reach = founder.manifest().cone_range_m;
                let nectar = nectar_sources(&view, &fv);
                for s in &bodies {
                    assert!(within(*s, &nectar, reach), "{founder:?} at {s:?} perches beyond {reach} m of nectar");
                }
            } else if let Some(glider) = phys.glider {
                let fruit = fruit_sources(&view, &fv);
                for s in &bodies {
                    assert!(
                        within(*s, &fruit, glider.roost_search_m),
                        "{founder:?} at {s:?} stands beyond {} m of fruit",
                        glider.roost_search_m
                    );
                }
            } else {
                let map = judged_route_map(&view, &phys, fauna.config().founding.clearance_margin_m);
                let food = food_on(&map, &view, &fv, &phys);
                for s in &bodies {
                    let c = map.component_of(*s).filter(|&c| c != usize::MAX);
                    let c = c.unwrap_or_else(|| panic!("{founder:?} at {s:?} is off the walking graph"));
                    let stock = food.get(&c).map_or(0.0, |f| f.stock);
                    assert!(stock > 0.0, "{founder:?} at {s:?}: component {c} holds no reachable food");
                }
            }
        }
    }
}
