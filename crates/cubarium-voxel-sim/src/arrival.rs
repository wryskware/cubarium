//! **Arrival by capacity** (Wrysk, 2026-12-03, `design/ecology-balance.md`,
//! "Populations and carrying capacity": "Arrival by capacity
//! is how the roster is set"): a lineage arrives when the level below it can carry its
//! smallest viable group; a world too small to carry a lineage does not get it.
//!
//! - **The roster** ([`open`], called by the founding): in the by-capacity mode
//!   ([`cubarium_voxel_fauna::ArrivalMode`]) no animal lineage is placed at founding. Every
//!   lineage the founding would have placed (bodies, packs or the egg bank) goes on the
//!   pending roster with its group: `arrival_group`, or the count the founding would have
//!   placed. A pack lineage's unit is one group of its `pack.arrival_size` adults (VH-PAIR:
//!   the Veilhound arrives as one mated pair). The tree-guard colony (founded per host) is
//!   not on it.
//! - **The check** ([`check`], once every `check_days` world days from
//!   [`crate::Sim::step`]): production is metered from the plant layer's cumulative
//!   ledger over the interval since the last check ([`Meter`]), so it is the last day's
//!   flow, never standing stock. Each pending lineage's supply and need are read with the
//!   food pyramid's arithmetic ([`crate::pyramid`]):
//!   - [`plant_eater_readiness`]: `plant_take_share × yearly production` of the foods it
//!     reaches (leaf and cap tissue inside its adult mouth band, fruit, nectar, leaf
//!     litter, film) against its group's yearly take (spend plus young over its foods'
//!     yield, over what a bite keeps after spill);
//!   - [`hunter_readiness`]: `hunter_take_share × yearly yield` of its living prey
//!     (each prey body's young a year grown to a carcass) against its group's yearly need.
//! - **Arrival**: a lineage ready at every check for `sustain_days` arrives by the
//!   founding's own placement and stores ([`crate::habitat::arrive`]), fed. How many
//!   ([`arriving_units`], ARRIVAL-3): what that check's supply carries at the take share,
//!   no fewer than the smallest viable group and no more than the founding count scaled by
//!   land (`fill`; off, exactly the smallest group). After that it
//!   grows only by breeding: no top-ups. A lineage that is never ready stays pending, and
//!   the census says so. Veilhound extinction is permanent. Other lineages can use
//!   `rearrive`, off by default.
//!
//! **Cost**: one float comparison a tick ([`cubarium_voxel_fauna::arrival::Arrivals::due`]).
//! Once a world day: the ledger read (a few dozen sums), the prey count (one pass over the
//! bodies), and for each pending lineage that eats leaf or cap tissue one pass over the
//! stands' layers and the ground-cover cells to split each species' production by its
//! mouth band. Nothing for a lineage that has arrived.

use cubarium_voxel::World;
use cubarium_voxel_fauna::arrival::{ArrivalRecord, ArrivalState, Arrivals, ProductionMeter};
use cubarium_voxel_fauna::{BirthMode, Fauna, FaunaConfig, Food, Founder, FounderPhysiology, Founding, TICK_HZ};
use cubarium_voxel_flora::{Flora, FloraView, Species};

use crate::pyramid;

/// The plant foods a plant-eater's readiness reads, the order the census and tests use.
pub const PLANT_FOODS: [Food; 6] = [Food::Foliage, Food::CapTissue, Food::Fruit, Food::Nectar, Food::Litter, Food::Film];

/// World seconds now.
pub fn now_s(world: &World) -> f64 {
    world.tick() as f64 / f64::from(TICK_HZ)
}

/// **A lineage's yearly budget per adult body**, from its config alone (the pyramid tool's
/// reading, `cubarium-webmodel/examples/pyramid.rs`): what a body spends, the young it can
/// make and their cost, and the carcass a hunter gets from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Budget {
    /// Upkeep (awake for the day's daylight share, asleep at `sleep_upkeep` the rest) plus
    /// movement at the lineage's `arrival_effort` of cruise while awake, of an adult body,
    /// kg a year.
    pub spend: f64,
    /// The most young a year one adult makes ([`pyramid::young_per_adult_year`]).
    pub young: f64,
    /// What they cost: `young ×` the egg or the birth package, kg a year.
    pub young_cost: f64,
    /// Young (eggs) at one event: a pack's litter, an egg-layer's clutch, a birth.
    pub per_event: f64,
    /// A killed adult: its body plus `carcass_reserve` of its reserve cap, kg.
    pub carcass: f64,
}

/// [`Budget`] of `founder` under `phys`, on a world of `clocks`.
pub fn budget(
    founder: Founder,
    phys: &FounderPhysiology,
    clocks: &cubarium_voxel::weather::EcologyClocks,
    cfg: &cubarium_voxel_fauna::ArrivalConfig,
) -> Budget {
    let _ = founder;
    let sc = &phys.core;
    let r = sc.reproduction;
    let body = sc.body_max;
    let awake = clocks.daylight;
    let year_s = clocks.bio_year_s;
    let upkeep = sc.maintenance_per_s * body * (awake + (1.0 - awake) * phys.sleep_upkeep);
    let motor = phys.motor_respiration_per_s * body * awake * phys.arrival_effort;
    // A larva lineage's young start as eggs on a host's leaves, as an egg-layer's do.
    let is_egg = r.mode == BirthMode::Eggs || phys.larva.is_some();
    let (per_event, breeders) = match phys.pack {
        Some(k) => (f64::from(k.litter_size_max), 1.0 / k.pack_size.max(1) as f64),
        None if is_egg => (f64::from(r.clutch_max.max(r.clutch_size).max(1)), 1.0),
        None => (f64::from(r.young_per_birth.max(1)), 1.0),
    };
    let pregnancy = if r.mode == BirthMode::Gestation { r.gestation_s } else { 0.0 };
    let cycle = pregnancy + r.birth_interval_s + r.surplus_hold_s;
    let young = if r.breeds { pyramid::young_per_adult_year(year_s, r.litters_per_year, per_event, cycle, breeders) } else { 0.0 };
    let unit = if is_egg { r.egg_organic } else { sc.birth_cost };
    // BELLWING-LIFE: a nesting lineage breeds through its nest: a brood of `brood_well_fed`
    // every `brood_interval_s`, by a female (half the adults), each young fledged at
    // `fledge_fraction` of an adult.
    let (per_event, young, unit) = match phys.nest {
        Some(t) => {
            let broods = if t.brood_interval_s > 0.0 { year_s / t.brood_interval_s } else { 0.0 };
            (f64::from(t.brood_well_fed), 0.5 * broods * f64::from(t.brood_well_fed), t.fledge_fraction * body)
        }
        None => (per_event, young, unit),
    };
    Budget {
        spend: (upkeep + motor) * year_s,
        young,
        young_cost: young * unit,
        per_event,
        carcass: body + cfg.carcass_reserve * sc.reserve_of(body),
    }
}

/// Whether `phys` lives on plants (any of [`PLANT_FOODS`] in its diet) rather than as a
/// hunter (a hunter table and no plant food).
pub fn eats_plants(phys: &FounderPhysiology) -> bool {
    PLANT_FOODS.iter().any(|&f| phys.diet.eats(f))
}

/// The lineages the roster carries: those founded as bodies, packs or an egg bank. The
/// tree-guard colony (per host) and the player's colonists are not on it.
pub fn on_roster(phys: &FounderPhysiology) -> bool {
    matches!(phys.founding, Founding::Bodies | Founding::Pack | Founding::Clutches | Founding::Pods)
}

/// A group of `units` (bodies, packs or clutches) in bodies. A pack that arrives is its
/// table's [`cubarium_voxel_fauna::Pack::arrival_bodies`] (VH-PAIR: the Veilhound's 2, a
/// mated pair), not the founding `pack_size`.
pub fn group_bodies(phys: &FounderPhysiology, b: &Budget, units: usize) -> f64 {
    units as f64
        * match phys.founding {
            Founding::Pack => phys.pack.map_or(1, |k| k.arrival_bodies()) as f64,
            Founding::Clutches => b.per_event,
            _ => 1.0,
        }
}

/// The plant layer's cumulative production counters now ([`ProductionMeter`]).
pub fn meter_now(flora: &Flora, at_s: f64) -> ProductionMeter {
    let l = &flora.view().ledger;
    let stands_set: f64 = l.fruit_set_by.iter().map(|s| s[0] + s[1]).sum();
    let vine_fruit = (l.fruit_set[0] + l.fruit_set[1] - stands_set).max(0.0);
    // MYC-SWITCH: the glowcap's cap tissue is its troops' caps and the grazeable share of its
    // mycelium's growth (`design/glowcap-troops-plan-2026-12-14.md`), no longer a stand's
    // foliage: both are booked under the glowcap's own column.
    let mut foliage_built = l.foliage_built;
    let graze = flora.config().mycelium.graze_fraction.clamp(0.0, 1.0);
    foliage_built[Species::Glowcap.index()] += l.caps_built + graze * l.myc_grown;
    ProductionMeter {
        at_s,
        foliage_built,
        vine_foliage_built: l.vine_foliage_built,
        litter: l.shed_organic.iter().sum::<f64>() + l.vine_litter,
        fruit: l.fruit_made.iter().sum::<f64>() + vine_fruit,
        nectar: l.nectar_made,
        film: l.film_produced,
        ..ProductionMeter::default()
    }
}

fn meter_with_fauna(flora: &Flora, fauna: &Fauna, at_s: f64) -> ProductionMeter {
    let emerged = fauna.view().ledger.rimling.adults_emerged;
    ProductionMeter {
        rimling_emerged_heads: emerged.heads,
        rimling_emerged_organic: emerged.organic,
        ..meter_now(flora, at_s)
    }
}

/// Eggs and young count even when the world has no adult pods.
pub(crate) fn rimlings_present(fauna: &Fauna) -> bool {
    let stock = fauna.view().rimling_stocks();
    stock.eggs > 0 || stock.young > 0.0 || stock.adults > 0
}

/// **Production over an interval, kg a year**: the counters' growth between two meters,
/// scaled from the interval to a biological year. Zero for an empty interval.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Production {
    pub foliage: [f64; Species::COUNT],
    pub vine_foliage: f64,
    pub rimling_heads: f64,
    pub rimling_organic: f64,
    pub litter: f64,
    pub fruit: f64,
    pub nectar: f64,
    pub film: f64,
}

impl Production {
    pub fn between(from: &ProductionMeter, to: &ProductionMeter, year_s: f64) -> Production {
        let dt = to.at_s - from.at_s;
        let d = |a: f64, b: f64| pyramid::annual_flow(a, b, dt, year_s);
        Production {
            foliage: std::array::from_fn(|i| d(from.foliage_built[i], to.foliage_built[i])),
            vine_foliage: d(from.vine_foliage_built, to.vine_foliage_built),
            rimling_heads: d(from.rimling_emerged_heads, to.rimling_emerged_heads),
            rimling_organic: d(from.rimling_emerged_organic, to.rimling_emerged_organic),
            litter: d(from.litter, to.litter),
            fruit: d(from.fruit, to.fruit),
            nectar: d(from.nectar, to.nectar),
            film: d(from.film, to.film),
        }
    }
}

/// **Each species' share of its leaf (or cap) capacity inside `phys`'s adult mouth band**,
/// read on level ground at the plant's own support face: over every stand and ground-cover
/// stock of a species the diet accepts, the capacity above the grazing floor of the layers
/// whose cell the band reaches, over that of all its layers. 0 for a species the diet does
/// not accept or with no capacity. How a species' production over the day is split by
/// height (the pyramid tool's band split, read from the live crowns).
pub fn band_shares(fv: &FloraView<'_>, phys: &FounderPhysiology, voxel_m: f64) -> [f64; Species::COUNT] {
    let body = phys.adult_body();
    let mut inside = [0.0f64; Species::COUNT];
    let mut all = [0.0f64; Species::COUNT];
    for stand in fv.stands.iter() {
        let sc = fv.config.species(stand.species);
        if !phys.diet.accepts(sc.trophic) {
            continue;
        }
        let band = body.mouth_layers(stand.site.y, voxel_m);
        let k = stand.species.index();
        for l in fv.layers(stand) {
            let w = (l.capacity - l.floor).max(0.0);
            all[k] += w;
            if band.contains(&l.cell) {
                inside[k] += w;
            }
        }
    }
    for cell in fv.field.sorted() {
        let band = body.mouth_layers(cell.site.y, voxel_m);
        for s in &cell.stocks {
            if !phys.diet.accepts(fv.config.species(s.species).trophic) {
                continue;
            }
            let k = s.species.index();
            all[k] += cubarium_voxel_flora::stock_reach(fv.config, cell.site, cell.faces, s, None).1;
            inside[k] += cubarium_voxel_flora::stock_reach(fv.config, cell.site, cell.faces, s, Some(&band)).1;
        }
    }
    std::array::from_fn(|k| if all[k] > 0.0 { (inside[k] / all[k]).clamp(0.0, 1.0) } else { 0.0 })
}

/// What a readiness check compared, kg a year.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Readiness {
    /// The share of yearly production (or prey yield) the group may take.
    pub supply: f64,
    /// What the group must take.
    pub need: f64,
}

impl Readiness {
    /// Ready: some supply, and it covers a finite need.
    pub fn ready(&self) -> bool {
        self.supply > 0.0 && self.need.is_finite() && self.supply >= self.need
    }
}

/// **A plant-eater's readiness**: `share ×` the yearly production of the foods its diet
/// eats among [`PLANT_FOODS`] (`food_production`, kg a year each, leaf and cap tissue
/// already inside its band) against `bodies` × its yearly take: `(spend + young_cost)`
/// over the production-weighted yield of those foods ([`pyramid::swallowed_need`]), over
/// what a bite keeps after `spill` ([`pyramid::removal_need`]). With one food that is the
/// pyramid's own `share × production` against `bodies ×` take; with several it compares
/// what the group could digest with what it must.
pub fn plant_eater_readiness(
    phys: &FounderPhysiology,
    b: &Budget,
    bodies: f64,
    share: f64,
    food_production: &[(Food, f64)],
) -> Readiness {
    let eaten: Vec<(f64, f64)> = food_production
        .iter()
        .filter(|(f, _)| phys.diet.eats(*f))
        .map(|&(f, p)| (p.max(0.0), phys.yield_for(f)))
        .collect();
    let total: f64 = eaten.iter().map(|e| e.0).sum();
    let food_yield = if total > 0.0 {
        eaten.iter().map(|e| e.0 * e.1).sum::<f64>() / total
    } else if eaten.is_empty() {
        0.0
    } else {
        eaten.iter().map(|e| e.1).sum::<f64>() / eaten.len() as f64
    };
    let take = pyramid::removal_need(pyramid::swallowed_need(b.spend, b.young_cost, food_yield), phys.bite_spill_fraction);
    Readiness { supply: share * total, need: bodies * take }
}

/// **A hunter's readiness**: `share ×` its prey's yearly yield, each prey lineage's
/// breeding adults `n` (bodies at `birth_body`; [`check`] counts them, young add nothing)
/// making `young` a year grown to `carcass` ([`pyramid::prey_yield`],
/// the whole carcass eaten), against `bodies ×` its yearly need of carrion
/// ([`pyramid::swallowed_need`] at its carrion yield).
pub fn hunter_readiness(phys: &FounderPhysiology, b: &Budget, bodies: f64, share: f64, prey: &[(f64, Budget)]) -> Readiness {
    let yield_kg: f64 = prey.iter().map(|(n, q)| pyramid::prey_yield(*n, q.young, q.carcass, 1.0)).sum();
    let need = pyramid::swallowed_need(b.spend, b.young_cost, phys.yield_for(Food::Carrion));
    Readiness { supply: share * yield_kg, need: bodies * need }
}

/// **How many arrive** (ARRIVAL-3, decided by the parent): in `founding_count`'s units
/// (bodies, packs or clutches), `clamp(floor(supply / need of one unit), group, ceiling)`,
/// where `read` is the arriving check's ([`Readiness::supply`] is already the take share of
/// the production or prey yield, and [`Readiness::need`] is the group's, so one unit needs
/// `need / group`). `group` is the smallest viable group readiness tested; `ceiling` the
/// founding count the world would have placed (below `group`, the group is the most too).
/// `fill` off: exactly `group`. A need of zero carries the ceiling.
pub fn arriving_units(read: Readiness, group: usize, ceiling: usize, fill: bool) -> usize {
    let most = ceiling.max(group);
    if !fill || group == 0 || most == group {
        return group;
    }
    let carried = if read.need > 0.0 {
        let per_unit = read.need / group as f64;
        let n = (read.supply / per_unit).floor();
        if n.is_finite() && n >= 0.0 { n.min(most as f64) as usize } else { most }
    } else {
        most
    };
    carried.clamp(group, most)
}

/// The lineages `founder`'s readiness counts under `config`: its prey table (itself left
/// out) and the bellwings when it catches them (the pyramid tool's list), less every lineage
/// whose grown body is not worth its while ([`cubarium_voxel_fauna::Hunter::worth_hunting`]
/// on the size of the prey's `body_max`, the carcass the yield counts, against the hunter's
/// adult size), and less every lineage whose grown body the arriving group cannot take
/// (VH-PAIR-TAKEABLE: [`cubarium_voxel_fauna::group_takes_grown`] with the window of
/// [`arriving_strikers`] grown hunters, the strike's own size test). Both are the tests its
/// strike applies to each body, so its readiness counts only the prey the group that arrives
/// will hunt.
pub fn prey_of(config: &FaunaConfig, founder: Founder) -> Vec<Founder> {
    let phys = config.founder(founder);
    let Some(h) = phys.active_hunter() else { return Vec::new() };
    let mut prey: Vec<Founder> = Founder::ALL.into_iter().filter(|q| h.prey[q.index()] && *q != founder).collect();
    if phys.catch_bellwings && !prey.contains(&Founder::Bellwing) {
        prey.push(Founder::Bellwing);
    }
    let strikers = arriving_strikers(phys);
    prey.retain(|q| {
        let qp = config.founder(*q);
        h.worth_hunting(qp.size(qp.core.body_max), phys.size(phys.core.body_max))
            && cubarium_voxel_fauna::group_takes_grown(config, founder, strikers, *q)
    });
    prey
}

/// **The hunters of an arriving group that strike together** (VH-PAIR-TAKEABLE): a pack
/// lineage's [`cubarium_voxel_fauna::Pack::arrival_bodies`] (the Veilhound's mated pair; the
/// strike's window sums a striker and its participating packmates), and 1 for a hunter with
/// no pack table (each strikes alone, measured against its own size).
pub fn arriving_strikers(phys: &FounderPhysiology) -> usize {
    phys.pack.map_or(1, |k| k.arrival_bodies())
}

/// **Open the roster** at founding: `groups` is each lineage's group in `founding_count`'s
/// units with its state ([`ArrivalState::Pending`], or [`ArrivalState::Arrived`] for life
/// authored onto the map before the founding); `ceilings` the most that may arrive, the
/// founding count the world would have placed, in the same units ([`arriving_units`]). The
/// meter starts now; the first check is due `check_days` world days on. Nothing on the
/// roster: no check is ever due.
pub fn open(
    world: &World,
    flora: &Flora,
    fauna: &mut Fauna,
    groups: [(ArrivalState, usize); Founder::COUNT],
    ceilings: [usize; Founder::COUNT],
) {
    let now = now_s(world);
    let cfg = fauna.config().founding.arrival;
    let clocks = world.config().ecology_clocks();
    let lineages: [ArrivalRecord; Founder::COUNT] = std::array::from_fn(|i| {
        let (state, group) = groups[i];
        if state == ArrivalState::Off {
            return ArrivalRecord::default();
        }
        let f = Founder::ALL[i];
        let phys = fauna.config().founder(f);
        let b = budget(f, phys, &clocks, &cfg);
        ArrivalRecord {
            state,
            group,
            ceiling: ceilings[i],
            group_bodies: group_bodies(phys, &b, group),
            arrived_s: (state == ArrivalState::Arrived).then_some(now),
            ..ArrivalRecord::default()
        }
    });
    let any = lineages.iter().any(|l| l.state != ArrivalState::Off);
    *fauna.arrivals_mut() = Arrivals {
        founded_s: now,
        next_check_s: any.then(|| now + cfg.check_days * clocks.day_s),
        meter: meter_with_fauna(flora, fauna, now),
        lineages,
    };
}

/// **SAVE-103: admit the lineages a loaded save predates** ([`Fauna::take_added_since_save`]:
/// a schema-103 world has no roster record for the rimling and the skewgaze). Each goes on the
/// roster pending, with the group and ceiling the founding of this world would give it
/// (`habitat::seed_pre_rolled_reserved`: the founding count scaled by this world's land, the
/// skewgaze's pair, the rimling's group at most its count), so it arrives when the world can
/// carry it, as in a new world. Nothing is admitted to a world founded with every lineage at
/// once (its roster holds no lineage at all), nor one the config leaves off the roster or at a
/// founding count of 0. Returns the lineages put on the roster, or why none could be when
/// the save predates some.
pub fn admit_added(world: &World, fauna: &mut Fauna) -> Result<Vec<Founder>, &'static str> {
    let added = fauna.take_added_since_save();
    let cfg = fauna.config().founding.arrival;
    if added.is_empty() {
        return Ok(Vec::new());
    }
    if !cfg.by_capacity() {
        return Err("its config founds every lineage at once, not by arrival");
    }
    if !fauna.arrivals().on() {
        return Err("it was founded with every lineage at once (its arrival roster is empty)");
    }
    let clocks = world.config().ecology_clocks();
    let scale = crate::habitat::land_scale(
        &fauna.config().founding,
        crate::habitat::land_m2(world, &crate::habitat::support_sites(world)),
    );
    let mut admitted = Vec::new();
    for f in added {
        let phys = fauna.config().founder(f);
        if !on_roster(phys) || fauna.arrivals().of(f).state != ArrivalState::Off {
            continue;
        }
        let wanted = if phys.founding_per_world {
            phys.founding_count
        } else {
            crate::habitat::scaled_count(phys.founding_count, scale)
        };
        let group = match f {
            Founder::Skewgaze if wanted < 2 => continue,
            Founder::Skewgaze => 2,
            _ if wanted == 0 => continue,
            _ => {
                let group = if phys.arrival_group > 0 { phys.arrival_group } else { wanted };
                if f == Founder::Rimling { group.min(wanted) } else { group }
            }
        };
        let b = budget(f, phys, &clocks, &cfg);
        let record = ArrivalRecord {
            state: ArrivalState::Pending,
            group,
            ceiling: wanted,
            group_bodies: group_bodies(phys, &b, group),
            ..ArrivalRecord::default()
        };
        let roster = fauna.arrivals_mut();
        roster.lineages[f.index()] = record;
        if roster.next_check_s.is_none() {
            roster.next_check_s = Some(now_s(world) + cfg.check_days * clocks.day_s);
        }
        admitted.push(f);
    }
    Ok(admitted)
}

/// What one check did: each lineage it brought in and the bodies placed (eggs, for an egg
/// bank).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Checked {
    pub arrived: Vec<(Founder, usize)>,
}

/// **The readiness check**, if one is due ([`Arrivals::due`]): meter production since the
/// last check, read every pending lineage's [`Readiness`] off the world as it stands, then
/// bring in every lineage that has been ready for `sustain_days`. Readiness is read for all
/// before any arrives, so the order of [`Founder::ALL`] decides nothing. Between ticks, in
/// serial code; deterministic for a world.
pub fn check(world: &World, flora: &mut Flora, fauna: &mut Fauna) -> Checked {
    let now = now_s(world);
    if !fauna.arrivals().due(now) {
        return Checked::default();
    }
    let meter = meter_with_fauna(flora, fauna, now);
    check_metered(world, flora, fauna, meter)
}

pub(crate) fn check_metered(world: &World, flora: &mut Flora, fauna: &mut Fauna, meter: ProductionMeter) -> Checked {
    let now = meter.at_s;
    let mut out = Checked::default();
    let cfg = fauna.config().founding.arrival;
    let clocks = world.config().ecology_clocks();
    let voxel_m = world.config().voxel_m;
    let production = Production::between(&fauna.arrivals().meter, &meter, clocks.bio_year_s);
    let mut alive = [0usize; Founder::COUNT];
    // The bodies at breeding size (`birth_body` of the physiology the body runs, the test
    // its own births apply): the adults a prey yield counts ([`pyramid::prey_yield`]).
    let mut adults = [0usize; Founder::COUNT];
    let mut clutches = [0usize; Founder::COUNT];
    {
        let v = fauna.view();
        for a in v.animals.iter() {
            if let Some(f) = a.founder {
                alive[f.index()] += 1;
                if a.body >= cubarium_voxel_fauna::effective_config(fauna.config(), a).birth_body {
                    adults[f.index()] += 1;
                }
            }
        }
        for c in v.clutches.iter() {
            clutches[c.lineage.index()] += 1;
        }
    }
    let mut roster = fauna.arrivals().clone();
    let rimlings_present = rimlings_present(fauna);
    // Veilhounds stay extinct. The existing re-arrival option still applies to other lineages.
    if cfg.rearrive {
        for f in Founder::ALL {
            let r = &mut roster.lineages[f.index()];
            let present = if f == Founder::Rimling {
                rimlings_present
            } else {
                alive[f.index()] > 0 || clutches[f.index()] > 0
            };
            if f != Founder::Chorister && r.state == ArrivalState::Arrived && !present {
                r.state = ArrivalState::Pending;
                r.ready_since_s = None;
            }
        }
    }
    let budgets: [Budget; Founder::COUNT] =
        std::array::from_fn(|i| budget(Founder::ALL[i], fauna.config().founder(Founder::ALL[i]), &clocks, &cfg));
    let mut arriving: Vec<(Founder, usize)> = Vec::new();
    for f in Founder::ALL {
        if roster.lineages[f.index()].state != ArrivalState::Pending {
            continue;
        }
        let phys = fauna.config().founder(f);
        let b = &budgets[f.index()];
        let bodies = roster.lineages[f.index()].group_bodies;
        let flower_nest = phys.nest.filter(|_| f != Founder::Skewgaze && phys.active_hunter().is_none());
        let read = if f == Founder::Rimling {
            Readiness {
                supply: cfg.rimling_take_share * pyramid::all_leaf(&production.foliage, production.vine_foliage, flora.config()),
                need: pyramid::rimling_leaf_need(bodies, clocks.bio_year_s / clocks.day_s, &cfg),
            }
        } else if f == Founder::Skewgaze {
            Readiness {
                supply: if rimlings_present && production.rimling_heads > 0.0 {
                    cfg.hunter_take_share * production.rimling_organic
                } else {
                    0.0
                },
                need: pyramid::skewgaze_pair_need(fauna.config(), clocks.bio_year_s),
            }
        } else if let Some(t) = flower_nest {
            // BELLWING-LIFE: a nesting lineage reads free flower patches, not nectar (nectar is
            // over a thousand times what a patch's female drinks). BELLWING-LIFE-FIX: ready when
            // the flowers hold one free patch (a pair can settle); it arrives as pairs for its
            // share of them ([`cubarium_voxel_fauna::nesting::arriving_pairs`]), not as the
            // group the founding would have placed. It never arrived on the 512 world: it waited
            // for a patch for each female of that group (5 for 9 bodies), the flowers held 0
            // then 5, and the sustain day ran past the run (`supply` and `need` are patches).
            let held = cubarium_voxel_fauna::nesting::held_discs(fauna.view().animals.iter(), f);
            let free = cubarium_voxel_fauna::nesting::free_patches(&world.view(), &flora.view(), &t, &held);
            Readiness { supply: free as f64, need: 1.0 }
        } else if eats_plants(phys) {
            let leaf = if phys.diet.eats(Food::Foliage) || phys.diet.eats(Food::CapTissue) {
                let shares = band_shares(&flora.view(), phys, voxel_m);
                let fv = flora.view();
                let (mut foliage, mut caps) = (0.0, 0.0);
                for s in Species::ALL {
                    // MYC-SWITCH: a troop's caps and the mycelium are eaten on the mouth's own
                    // face ([`meter_now`]), so all of the glowcap's is inside the band.
                    let share = if s == Species::Glowcap { 1.0 } else { shares[s.index()] };
                    let p = production.foliage[s.index()] * share;
                    match cubarium_voxel_fauna::Food::of_stand(fv.config.species(s).trophic) {
                        Food::CapTissue => caps += p,
                        _ => foliage += p,
                    }
                }
                (foliage, caps)
            } else {
                (0.0, 0.0)
            };
            let foods = [
                (Food::Foliage, leaf.0),
                (Food::CapTissue, leaf.1),
                (Food::Fruit, production.fruit),
                (Food::Nectar, production.nectar),
                (Food::Litter, production.litter),
                (Food::Film, production.film),
            ];
            plant_eater_readiness(phys, b, bodies, cfg.plant_take_share, &foods)
        } else {
            // A seed eater that also takes the odd bellwing (the seedporter) stays on plant
            // readiness above: the skewgaze is the one hunter routed ahead of its fruit.
            let prey: Vec<(f64, Budget)> =
                prey_of(fauna.config(), f).into_iter().map(|q| (adults[q.index()] as f64, budgets[q.index()])).collect();
            hunter_readiness(phys, b, bodies, cfg.hunter_take_share, &prey)
        };
        let ready = read.ready() && (f != Founder::Skewgaze
            || cubarium_voxel_fauna::skewgaze::arrival_site(fauna, world, flora).is_some());
        let r = &mut roster.lineages[f.index()];
        r.checked_s = Some(now);
        r.supply_kg_yr = read.supply;
        r.need_kg_yr = read.need;
        r.checks += 1;
        if ready {
            r.ready_checks += 1;
            let since = *r.ready_since_s.get_or_insert(now);
            if now - since >= cfg.sustain_days * clocks.day_s - 1e-6 {
                let units = if f == Founder::Skewgaze {
                    2
                } else if let Some(t) = flower_nest {
                    2 * cubarium_voxel_fauna::nesting::arriving_pairs(read.supply as usize, t.arrival_share, r.ceiling)
                } else {
                    arriving_units(read, r.group, r.ceiling, cfg.fill)
                };
                arriving.push((f, units));
            }
        } else {
            r.ready_since_s = None;
        }
    }
    roster.meter = meter;
    roster.next_check_s = Some(now + cfg.check_days * clocks.day_s);
    *fauna.arrivals_mut() = roster;
    for (f, units) in arriving {
        let births_before = fauna.view().ledger.births;
        let placed = crate::habitat::arrive(world, flora, fauna, f, units);
        pair_nesters(fauna, f, births_before);
        // A group with nowhere to stand has not arrived: it stays pending, ready, and is
        // tried again at the next check.
        if placed == 0 {
            continue;
        }
        let r = &mut fauna.arrivals_mut().lineages[f.index()];
        r.state = ArrivalState::Arrived;
        r.arrived_s = Some(now);
        r.arrived_bodies = placed;
        r.arrived_units = if f == Founder::Rimling { placed } else { units };
        out.arrived.push((f, placed));
    }
    out
}

/// **An arrival's follow-up**: a nesting lineage (a flower nester, not the skewgaze and not a
/// hunter) arrives as pairs, its bodies placed since `births_before` (the id allocator before
/// the arrival) female and male in turn, in id order. Nothing for any other lineage. The
/// readiness check and a re-founded save ([`crate::refound`]) both call it after
/// [`crate::habitat::arrive`].
pub(crate) fn pair_nesters(fauna: &mut Fauna, f: Founder, births_before: u64) {
    if f != Founder::Skewgaze && fauna.config().founder(f).nest.is_some() && fauna.config().founder(f).active_hunter().is_none() {
        let ids: Vec<u64> = fauna.view().animals.iter().filter(|a| a.founder == Some(f) && a.id >= births_before).map(|a| a.id).collect();
        for (k, id) in ids.into_iter().enumerate() {
            fauna.body_mut(id).nesting.female = Some(k % 2 == 0);
        }
    }
}
