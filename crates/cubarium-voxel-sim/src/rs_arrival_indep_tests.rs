//! **RS-ARRIVAL-TESTS (independent pass): the rimling and the skewgaze arrive by capacity,
//! and the bellwing and the seedporter arrive as before.** Requirement:
//! `/build/scratch/RS-ARRIVAL/brief.md` "Deliver" 1-3, with the parent's correction (only the
//! skewgaze is routed to hunter readiness ahead of its diet). Small hand-built worlds, explicit
//! knobs, and production handed to the check as hand-made meters
//! ([`arrival::check_metered`]), so every supply below is worked by hand from those meters:
//! a meter interval of `dt` seconds scales a counter's growth by `bio_year_s / dt`.
//! The rimling's need and the skewgaze pair's need are budget formulas the requirement leaves
//! to the implementation: the tests read them off the roster (checking only that they are
//! positive, finite and per head) and test readiness against them.

use cubarium_voxel::{Command as WorldCommand, Config, Material, Materials, World};
use cubarium_voxel_fauna::arrival::{ArrivalState, ProductionMeter};
use cubarium_voxel_fauna::bonds::BondKind;
use cubarium_voxel_fauna::pods::RimlingFounding;
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Food, Founder};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, Species, Trophic};

use crate::arrival::{self, Production};

fn close(a: f64, b: f64) -> bool {
    a == b || (a - b).abs() <= 1e-9 * a.abs().max(b.abs())
}

/// The egg-hatch moisture every fixture sets (pore fill, 0-1); the damp columns hold 0.4.
const HATCH: f64 = 0.2;

/// A 32 × 48 × 32 plain at 0.25 m (8 m square), soil on row 1. Every column holds pore water
/// at 0.4 of the soil's capacity, or with `half_dry` only the columns `x < 16`.
fn plain(half_dry: bool) -> (World, Flora) {
    let mut world = World::empty(Config { width: 32, height: 48, depth: 32, voxel_m: 0.25, ..Config::default() });
    let wet = 0.4 * Materials::DEFAULT.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..32 {
        for x in 0..32 {
            if !half_dry || x < 16 {
                world.apply(WorldCommand::AddWater { x, y: 1, z, volume_m3: wet });
            }
            world.apply(WorldCommand::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    let v = world.view();
    assert!(v.pore_at(4, 1, 4) >= HATCH, "fixture: damp soil is damp");
    if half_dry {
        assert!(v.pore_at(24, 1, 4) < HATCH, "fixture: dry soil is dry");
    }
    (world, Flora::new(Default::default()))
}

fn plant(world: &World, flora: &mut Flora, x: i64, z: u32, species: Species, wood_share: f64) {
    let wood = wood_share * flora.config().species(species).wood_max;
    assert!(flora.apply(world, FloraCommand::Seed { x, z, species, wood }), "fixture: {species:?} at ({x}, {z})");
}

/// Knobs every test states: hatch moisture, no re-arrival, check daily.
fn config() -> FaunaConfig {
    let mut cfg = FaunaConfig::default();
    cfg.rimling.egg_hatch_moisture = HATCH;
    let a = &mut cfg.founding.arrival;
    a.rearrive = false;
    a.fill = true;
    a.check_days = 1.0;
    cfg
}

/// Opens a roster of `entries` (lineage, state, group, ceiling) and sets its meter to zero at
/// time 0, so the next meter's counters are the interval's growth.
fn open(world: &World, flora: &Flora, fauna: &mut Fauna, entries: &[(Founder, ArrivalState, usize, usize)]) {
    let mut groups = [(ArrivalState::Off, 0usize); Founder::COUNT];
    let mut ceilings = [0usize; Founder::COUNT];
    for &(f, state, group, ceiling) in entries {
        groups[f.index()] = (state, group);
        ceilings[f.index()] = ceiling;
    }
    arrival::open(world, flora, fauna, groups, ceilings);
    fauna.arrivals_mut().meter = ProductionMeter { at_s: arrival::now_s(world), ..Default::default() };
}

fn skewgazes(fauna: &Fauna) -> Vec<u64> {
    fauna.view().animals.iter().filter(|a| a.founder == Some(Founder::Skewgaze)).map(|a| a.id).collect()
}

// ---------------------------------------------------------------------------------------
// Production and the leaf total.

/// Production between two meters 250 s apart on a 1,000 s year is each counter's growth × 4:
/// stand leaf 2 → 5 is 12 kg a year, vine leaf 1 → 1.5 is 2, rimling emergence 100 → 160
/// heads is 240 heads and 0.04 → 0.064 kg is 0.096 kg. A counter that fell (a reload) is no
/// flow, and an empty interval has none at all.
#[test]
fn production_between_meters_is_each_counters_growth_scaled_to_a_year() {
    let mut from = ProductionMeter { at_s: 500.0, vine_foliage_built: 1.0, rimling_emerged_heads: 100.0, rimling_emerged_organic: 0.04, fruit: 9.0, ..Default::default() };
    from.foliage_built[Species::Bloomcrown.index()] = 2.0;
    let mut to = ProductionMeter { at_s: 750.0, vine_foliage_built: 1.5, rimling_emerged_heads: 160.0, rimling_emerged_organic: 0.064, fruit: 3.0, ..Default::default() };
    to.foliage_built[Species::Bloomcrown.index()] = 5.0;
    let p = Production::between(&from, &to, 1000.0);
    assert!(close(p.foliage[Species::Bloomcrown.index()], 12.0), "{p:?}");
    assert!(close(p.vine_foliage, 2.0), "{p:?}");
    assert!(close(p.rimling_heads, 240.0), "{p:?}");
    assert!(close(p.rimling_organic, 0.096), "{p:?}");
    assert_eq!(p.fruit, 0.0, "a counter that fell is no production");
    let empty = Production::between(&to, &to, 1000.0);
    assert_eq!(empty, Production::default(), "an empty interval has no flow");
}

/// All leaf is every photosynthetic species' leaf plus the vine's, each once: 12 kg of
/// bloomcrown, 3 of vaulttree and 2 of vine are 17; the glowcap's 100 kg of cap tissue is not
/// leaf.
#[test]
fn all_leaf_counts_each_photosynthetic_species_and_the_vine_once_and_no_caps() {
    let flora = cubarium_voxel_flora::FloraConfig::default();
    assert_ne!(flora.species(Species::Glowcap).trophic, Trophic::Photo, "fixture: the glowcap is a fungus");
    let mut by = [0.0; Species::COUNT];
    by[Species::Bloomcrown.index()] = 12.0;
    by[Species::Vaulttree.index()] = 3.0;
    by[Species::Glowcap.index()] = 100.0;
    assert!(close(crate::pyramid::all_leaf(&by, 2.0, &flora), 17.0));
}

// ---------------------------------------------------------------------------------------
// The rimling.

/// Rimling readiness is `rimling_take_share ×` the yearly photosynthetic leaf (stands, field
/// and vine), never the plant-eaters' share and never caps, fruit or nectar. Shares set apart
/// (plant 0.5, rimling 0.04) so a mix-up shows. Check 1: no leaf (only caps, fruit, nectar):
/// supply 0, not ready. Check 2: leaf at 0.9 of the need: supply exact, not ready. Check 3:
/// 1.1 of the need: ready. The need is the group's: twice the heads, twice the need.
#[test]
fn rimling_readiness_is_its_own_share_of_all_photosynthetic_leaf_against_its_groups_need() {
    let (world, mut flora) = plain(false);
    let clocks = world.config().ecology_clocks();
    let day = clocks.day_s;
    let per_year = clocks.bio_year_s / day;
    let mut cfg = config();
    cfg.founding.arrival.plant_take_share = 0.5;
    cfg.founding.arrival.rimling_take_share = 0.04;
    cfg.founding.arrival.sustain_days = 1000.0;
    let f = Founder::Rimling;
    let mut fauna = Fauna::new(cfg);
    open(&world, &flora, &mut fauna, &[(f, ArrivalState::Pending, 10, 10)]);

    let mut m = ProductionMeter { at_s: day, fruit: 50.0, nectar: 50.0, ..Default::default() };
    m.foliage_built[Species::Glowcap.index()] = 50.0;
    arrival::check_metered(&world, &mut flora, &mut fauna, m.clone());
    let r = *fauna.arrivals().of(f);
    assert_eq!(r.supply_kg_yr, 0.0, "caps, fruit and nectar are not leaf: {r:?}");
    let need = r.need_kg_yr;
    assert!(need > 0.0 && need.is_finite(), "{r:?}");
    assert_eq!(r.ready_checks, 0);

    // Leaf over the next day, three quarters vaulttree and a quarter vine, so that
    // 0.04 × leaf × per_year = 0.9 need. Ten times as much glowcap grows alongside.
    let leaf = 0.9 * need / (0.04 * per_year);
    m.at_s += day;
    m.foliage_built[Species::Vaulttree.index()] += 0.75 * leaf;
    m.vine_foliage_built += 0.25 * leaf;
    m.foliage_built[Species::Glowcap.index()] += 10.0 * leaf;
    arrival::check_metered(&world, &mut flora, &mut fauna, m.clone());
    let r = *fauna.arrivals().of(f);
    assert!(close(r.supply_kg_yr, 0.04 * leaf * per_year), "the rimling's own share of all leaf: {r:?}");
    assert!(close(r.need_kg_yr, need), "{r:?}");
    assert_eq!(r.ready_checks, 0, "0.9 of the need is not ready: {r:?}");

    let leaf = 1.1 * need / (0.04 * per_year);
    m.at_s += day;
    m.foliage_built[Species::Bloomcrown.index()] += leaf;
    arrival::check_metered(&world, &mut flora, &mut fauna, m);
    let r = *fauna.arrivals().of(f);
    assert!(close(r.supply_kg_yr, 0.04 * leaf * per_year), "{r:?}");
    assert_eq!(r.ready_checks, 1, "1.1 of the need is ready: {r:?}");
    assert_eq!(r.ready_since_s, Some(3.0 * day));
    assert!(fauna.view().animals.is_empty() && fauna.view().rimling_stocks() == Default::default(), "the sustain keeps it pending");

    // The need is per head.
    let mut twice = Fauna::new(fauna.config().clone());
    open(&world, &flora, &mut twice, &[(f, ArrivalState::Pending, 20, 20)]);
    arrival::check_metered(&world, &mut flora, &mut twice, ProductionMeter { at_s: day, ..Default::default() });
    assert!(close(twice.arrivals().of(f).need_kg_yr, 2.0 * need), "twenty heads need twice ten");
}

/// An arriving rimling group is egg cohorts in damp soil under leafy hosts, and young, never
/// a body; it is at least its group and at most its ceiling. Two bloomcrowns on damp soil
/// (x = 5) and one on dry soil nearer the middle (x = 24), so a placement that skipped the damp
/// test would pick the dry one first. Group 4, ceiling 7, 3 eggs and 2 young a host, supply far
/// over the need: by hand 7 heads (the ceiling; the damp hosts hold 10), e.g. 3 + 3 eggs and
/// 1 young. For any split: every egg cell damp soil under a damp host, none under the dry
/// one, eggs and young together exactly 7, no body made.
#[test]
fn an_arriving_rimling_group_is_eggs_in_damp_soil_and_young_within_its_ceiling_and_never_a_body() {
    let (world, mut flora) = plain(true);
    for (x, z) in [(5, 8), (5, 24), (24, 16)] {
        plant(&world, &mut flora, x, z, Species::Bloomcrown, 0.5);
    }
    let clocks = world.config().ecology_clocks();
    let mut cfg = config();
    cfg.founding.arrival.sustain_days = 0.0;
    cfg.founding.arrival.rimling_take_share = 0.04;
    cfg.founding.arrival.rimling_eggs_per_host = 3;
    cfg.founding.arrival.rimling_young_per_host = 2;
    let f = Founder::Rimling;
    let mut fauna = Fauna::new(cfg);
    open(&world, &flora, &mut fauna, &[(f, ArrivalState::Pending, 4, 7)]);
    let births = fauna.view().ledger.births;
    let mut m = ProductionMeter { at_s: clocks.day_s, ..Default::default() };
    m.foliage_built[Species::Bloomcrown.index()] = 1.0e6;
    let out = arrival::check_metered(&world, &mut flora, &mut fauna, m);
    let r = *fauna.arrivals().of(f);
    assert!(r.supply_kg_yr > 100.0 * r.need_kg_yr, "fixture: leaf far over the need: {r:?}");
    let v = fauna.view();
    let stock = v.rimling_stocks();
    assert_eq!(r.state, ArrivalState::Arrived, "{r:?} {stock:?}");
    assert!(stock.eggs > 0, "eggs in the soil: {stock:?}");
    let heads = stock.eggs as f64 + stock.young;
    // ARRIVAL-3: supply far over the need carries the ceiling, and the two damp hosts hold
    // 2 × (3 + 2) = 10 heads, so exactly the ceiling arrives.
    assert!(close(heads, 7.0), "the ceiling, no more and no less: {stock:?}");
    assert_eq!(out.arrived.len(), 1);
    assert_eq!(out.arrived[0].0, f);
    assert!(close(out.arrived[0].1 as f64, heads), "the arrival books what was placed: {:?} {stock:?}", out.arrived);
    assert_eq!(stock.adults, 0, "no pods at arrival");
    assert!(v.animals.is_empty() && v.ledger.births == births, "never a body");
    let wv = world.view();
    for (site, cohorts) in v.eggs.cells() {
        assert!(!cohorts.is_empty());
        assert_eq!(wv.material_at(i64::from(site.x), site.y, site.z), Material::Soil, "eggs at {site:?}");
        assert!(wv.pore_at(i64::from(site.x), site.y, site.z) >= HATCH, "eggs in damp soil, not at {site:?}");
        assert_eq!(site.x, 5, "eggs under a damp host, not the dry one: {site:?}");
    }
}

/// Presence for re-arrival is eggs + young + pods. With `rearrive` on and leaf far over the
/// need, a world holding only a dormant egg bank, or only young, or only a settled pod keeps
/// the rimling arrived and founds nothing more; a world with none left re-founds; with
/// `rearrive` off nothing comes back.
#[test]
fn rimlings_in_any_one_stage_are_present_and_only_an_empty_world_refounds() {
    let base = RimlingFounding {
        near: None,
        require_damp_soil: false,
        head_limit: 5,
        egg_cells: 0,
        eggs_per_cell: 0,
        young_hosts: 0,
        young_per_host: 0.0,
        pods: 0,
        heads_per_pod: 0,
    };
    let cases = [
        ("eggs only", RimlingFounding { egg_cells: 1, eggs_per_cell: 5, ..base }, true),
        ("young only", RimlingFounding { young_hosts: 1, young_per_host: 5.0, ..base }, true),
        ("a pod only", RimlingFounding { pods: 1, heads_per_pod: 5, ..base }, true),
        ("none left", base, true),
        ("none left, rearrive off", base, false),
    ];
    for (name, plan, rearrive) in cases {
        let (world, mut flora) = plain(false);
        plant(&world, &mut flora, 8, 16, Species::Bloomcrown, 0.5);
        let clocks = world.config().ecology_clocks();
        let mut cfg = config();
        cfg.founding.arrival.rearrive = rearrive;
        cfg.founding.arrival.sustain_days = 0.0;
        cfg.founding.arrival.rimling_eggs_per_host = 3;
        cfg.founding.arrival.rimling_young_per_host = 1;
        let f = Founder::Rimling;
        let mut fauna = Fauna::new(cfg);
        fauna.found_rimlings(&world, &flora, &plan);
        let before = fauna.view().rimling_stocks();
        let held = before.eggs > 0 || before.young > 0.0 || before.adults > 0;
        assert_eq!(held, name.starts_with("eggs") || name.starts_with("young") || name.starts_with("a pod"), "fixture {name}: {before:?}");
        if name == "eggs only" {
            assert!(before.young == 0.0 && before.adults == 0, "fixture: a dormant egg bank alone");
        }
        open(&world, &flora, &mut fauna, &[(f, ArrivalState::Arrived, 4, 4)]);
        let mut m = ProductionMeter { at_s: clocks.day_s, ..Default::default() };
        m.foliage_built[Species::Bloomcrown.index()] = 1.0e6;
        let out = arrival::check_metered(&world, &mut flora, &mut fauna, m);
        let after = fauna.view().rimling_stocks();
        let r = *fauna.arrivals().of(f);
        if held || !rearrive {
            assert!(out.arrived.is_empty(), "{name}: nothing re-founded: {:?}", out.arrived);
            assert_eq!(after, before, "{name}: stocks untouched");
            assert_eq!(r.state, ArrivalState::Arrived, "{name}: {r:?}");
        } else {
            assert_eq!(r.state, ArrivalState::Arrived, "{name}: arrived again: {r:?}");
            assert_eq!(r.arrived_s, Some(clocks.day_s), "{name}: {r:?}");
            assert!(after.eggs > 0 && after.eggs as f64 + after.young <= 4.0, "{name}: a new founding within the ceiling: {after:?}");
            assert!(fauna.view().animals.is_empty(), "{name}: never a body");
        }
    }
}

// ---------------------------------------------------------------------------------------
// The skewgaze.

/// The skewgaze's supply is `hunter_take_share ×` the rimlings' emerged tissue a year, never
/// its fruit (in its diet) and never a flower-patch count, even with the bellwing's nest
/// table. Hunter share 0.3 and plant share 0.9 set apart. A crowned vaulttree stands free in
/// every case here.
/// - Rimlings in the soil but none emerging, fruit and nectar plentiful: supply 0, no birds,
///   with its own (no) nest table and with the bellwing's.
/// - 1 kg emerging over half a day: supply `0.3 × 1 × bio_year_s / (day_s / 2)`, and the
///   pair arrives as exactly two birds, each the other's mate, one female and one male.
#[test]
fn the_skewgaze_reads_rimling_emergence_at_the_hunter_share_and_arrives_as_one_bonded_pair() {
    let f = Founder::Skewgaze;
    for (emerged, bellwing_nest) in [(false, false), (false, true), (true, false)] {
        let (world, mut flora) = plain(false);
        plant(&world, &mut flora, 16, 16, Species::Vaulttree, 1.0);
        let clocks = world.config().ecology_clocks();
        let mut cfg = config();
        cfg.founding.arrival.sustain_days = 0.0;
        cfg.founding.arrival.hunter_take_share = 0.3;
        cfg.founding.arrival.plant_take_share = 0.9;
        assert!(cfg.founder(f).diet.eats(Food::Fruit), "fixture: fruit is in its diet");
        if bellwing_nest {
            cfg.founders[f.index()].nest = cfg.founder(Founder::Bellwing).nest;
        }
        let mut fauna = Fauna::new(cfg);
        fauna.found_rimlings(&world, &flora, &RimlingFounding {
            near: None, require_damp_soil: false, head_limit: 10, egg_cells: 1, eggs_per_cell: 10,
            young_hosts: 0, young_per_host: 0.0, pods: 0, heads_per_pod: 0,
        });
        assert!(fauna.view().rimling_stocks().eggs > 0, "fixture: rimlings present");
        open(&world, &flora, &mut fauna, &[(f, ArrivalState::Pending, 2, 2)]);
        let half_day = 0.5 * clocks.day_s;
        let m = ProductionMeter {
            at_s: half_day,
            rimling_emerged_heads: if emerged { 2500.0 } else { 0.0 },
            rimling_emerged_organic: if emerged { 1.0 } else { 0.0 },
            fruit: 1.0e4,
            nectar: 1.0e4,
            ..Default::default()
        };
        let out = arrival::check_metered(&world, &mut flora, &mut fauna, m);
        let r = *fauna.arrivals().of(f);
        let birds = skewgazes(&fauna);
        if !emerged {
            assert_eq!(r.supply_kg_yr, 0.0, "nest table {bellwing_nest}: no emergence, no supply (not fruit, not patches): {r:?}");
            assert_eq!((r.state, birds.len()), (ArrivalState::Pending, 0), "nest table {bellwing_nest}");
            assert!(out.arrived.is_empty());
            continue;
        }
        assert!(close(r.supply_kg_yr, 0.3 * 1.0 * clocks.bio_year_s / half_day), "{r:?}");
        assert!(r.need_kg_yr > 0.0 && r.need_kg_yr.is_finite() && r.supply_kg_yr > r.need_kg_yr, "fixture: ample supply: {r:?}");
        assert_eq!(out.arrived, vec![(f, 2)], "{r:?}");
        assert_eq!(r.state, ArrivalState::Arrived);
        assert_eq!(birds.len(), 2, "one pair, two birds");
        let mate = |a: u64, b: u64| fauna.bonds_of(a).iter().any(|x| x.peer == b && x.kind == BondKind::Mate);
        assert!(mate(birds[0], birds[1]) && mate(birds[1], birds[0]), "each the other's mate: {:?} {:?}", fauna.bonds_of(birds[0]), fauna.bonds_of(birds[1]));
        let females = fauna.view().animals.iter().filter(|a| a.founder == Some(f) && cubarium_voxel_fauna::nesting::female(a)).count();
        assert_eq!(females, 1, "a female and a male");
        let census = cubarium_voxel_fauna::skewgaze::census(&fauna);
        assert_eq!((census.pairs, census.grounds), (1, 1), "{census:?}");
    }
}

/// With rimlings emerging in plenty the skewgaze still needs a free crowned vaulttree: on a
/// plain of bloomcrowns, or under a vaulttree another pair holds, it is ready on food but not
/// placed and stays pending, no bird made. Asked for one bird, the founding places none.
#[test]
fn the_skewgaze_without_a_free_crowned_vaulttree_is_not_placed_and_never_comes_as_one_bird() {
    let f = Founder::Skewgaze;
    for held in [false, true] {
        let (world, mut flora) = plain(false);
        plant(&world, &mut flora, 16, 16, if held { Species::Vaulttree } else { Species::Bloomcrown }, 1.0);
        let clocks = world.config().ecology_clocks();
        let mut cfg = config();
        cfg.founding.arrival.sustain_days = 0.0;
        let mut fauna = Fauna::new(cfg);
        fauna.found_rimlings(&world, &flora, &RimlingFounding {
            near: None, require_damp_soil: false, head_limit: 10, egg_cells: 1, eggs_per_cell: 10,
            young_hosts: 0, young_per_host: 0.0, pods: 0, heads_per_pod: 0,
        });
        if held {
            cubarium_voxel_fauna::skewgaze::found_pair(&mut fauna, &world, &flora, 4.0, 4.0).expect("fixture: a pair holds the only tree");
        }
        let resident = skewgazes(&fauna);
        open(&world, &flora, &mut fauna, &[(f, ArrivalState::Pending, 2, 2)]);
        let m = ProductionMeter { at_s: clocks.day_s, rimling_emerged_heads: 2500.0, rimling_emerged_organic: 1.0, ..Default::default() };
        let out = arrival::check_metered(&world, &mut flora, &mut fauna, m);
        let r = *fauna.arrivals().of(f);
        assert!(r.supply_kg_yr > r.need_kg_yr, "fixture: food enough: {r:?}");
        assert!(out.arrived.is_empty(), "held {held}: {:?}", out.arrived);
        assert_eq!(r.state, ArrivalState::Pending, "held {held}: {r:?}");
        assert_eq!(skewgazes(&fauna), resident, "held {held}: no bird added");
    }
    let (world, mut flora) = plain(false);
    plant(&world, &mut flora, 16, 16, Species::Vaulttree, 1.0);
    let mut fauna = Fauna::new(config());
    assert!(cubarium_voxel_fauna::skewgaze::arrival_site(&fauna, &world, &flora).is_some(), "fixture: a free crowned tree");
    assert_eq!(crate::habitat::arrive(&world, &mut flora, &mut fauna, f, 1), 0, "one bird is not a pair");
    assert!(skewgazes(&fauna).is_empty(), "never one bird");
}

// ---------------------------------------------------------------------------------------
// The bellwing and the seedporter, as before the package.

/// A 64 × 14 × 8 ring at 0.25 m, soil rows 1..=3, the day clock off, with one cluster of three
/// bloomcrowns (columns 20, 22, 24 on row 4, 1 m end to end), grown until each holds nectar.
/// With a claim of 3 units within 2 m that cluster is exactly one free flower patch.
fn one_flower_patch() -> (World, Flora) {
    use cubarium_voxel::weather::{DayClock, DayMode};
    let mut world = World::empty(Config {
        width: 64,
        height: 14,
        depth: 8,
        voxel_m: 0.25,
        topology: cubarium_voxel::Topology::Ring,
        seed: 5,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..Config::default()
    });
    for z in 0..8 {
        for x in 0..64 {
            for y in 1..=3 {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let mut fc = cubarium_voxel_flora::FloraConfig::default();
    fc.bloomcrown.nectar_per_s = 1e-3;
    fc.bloomcrown.nectar_cap = 2e-3;
    fc.groundcover_field = false;
    let mut flora = Flora::new(fc);
    for x in [20, 22, 24] {
        plant(&world, &mut flora, x, 4, Species::Bloomcrown, 0.23);
    }
    for _ in 0..60 {
        flora.step(&mut world);
    }
    let full = flora.view().stands.iter().filter(|s| s.species == Species::Bloomcrown && s.nectar > 0.0).count();
    assert_eq!(full, 3, "fixture: every crown holds nectar");
    (world, flora)
}

/// The bellwing and the seedporter pending together; nothing alive; one day's meter with
/// fruit `F` and nectar `N`, nothing else.
/// - Bellwing: its free flower patches against one patch, whatever the nectar: supply 1,
///   need 1, ready.
/// - Seedporter (fruit in its diet, a hunter of the odd bellwing): plant readiness,
///   `plant_take_share × F × bio_year_s / day_s` against its group × (spend + young cost) /
///   fruit yield / (1 - spill), from its budget; ready with no bellwing alive. A hunter's
///   reading would see no prey and no supply.
#[test]
fn the_bellwing_reads_flower_patches_and_the_seedporter_plant_supply_as_before() {
    let (world, mut flora) = one_flower_patch();
    let clocks = world.config().ecology_clocks();
    let (bw, sp) = (Founder::Bellwing, Founder::Seedporter);
    let mut cfg = config();
    cfg.founding.arrival.sustain_days = 1000.0;
    cfg.founding.arrival.plant_take_share = 0.3;
    cfg.founding.arrival.hunter_take_share = 0.6;
    {
        let t = cfg.founders[bw.index()].nest.as_mut().expect("fixture: the bellwing nests");
        t.patch_units = 3.0;
        t.patch_radius_m = 2.0;
    }
    let phys = *cfg.founder(sp);
    assert!(phys.diet.eats(Food::Fruit) && !phys.diet.eats(Food::Nectar) && phys.nest.is_none(), "fixture: a fruit eater, no nest");
    assert!(phys.active_hunter().is_some(), "fixture: the seedporter also hunts (the odd bellwing)");
    let mut fauna = Fauna::new(cfg);
    open(&world, &flora, &mut fauna, &[(bw, ArrivalState::Pending, 4, 20), (sp, ArrivalState::Pending, 3, 3)]);
    let (fruit, nectar) = (2.0, 500.0);
    let m = ProductionMeter { at_s: clocks.day_s, fruit, nectar, ..Default::default() };
    arrival::check_metered(&world, &mut flora, &mut fauna, m);
    assert!(fauna.view().animals.is_empty(), "nothing alive, nothing arrived");

    let r = *fauna.arrivals().of(bw);
    assert_eq!((r.supply_kg_yr, r.need_kg_yr), (1.0, 1.0), "one free patch against one patch: {r:?}");
    assert_eq!(r.ready_checks, 1, "{r:?}");

    let r = *fauna.arrivals().of(sp);
    let year = clocks.bio_year_s / clocks.day_s;
    assert!(close(r.supply_kg_yr, 0.3 * fruit * year), "plant share of the fruit: {r:?}");
    let cfg = fauna.config();
    let b = arrival::budget(sp, cfg.founder(sp), &clocks, &cfg.founding.arrival);
    let need = r.group_bodies * (b.spend + b.young_cost) / phys.yield_for(Food::Fruit) / (1.0 - phys.bite_spill_fraction);
    assert!(close(r.group_bodies, 3.0), "{r:?}");
    assert!(close(r.need_kg_yr, need), "{r:?}, by hand {need}");
    assert!(r.supply_kg_yr > r.need_kg_yr, "fixture: fruit enough: {r:?}");
    assert_eq!(r.ready_checks, 1, "ready with no bellwing alive: {r:?}");
}
