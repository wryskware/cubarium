//! MYC-SWITCH independent tests (package 4 of `design/glowcap-troops-plan-2026-12-14.md`)
//! through the sim crate's public paths: a new world's founding (`habitat::seed_pre_rolled`)
//! founds mycelium networks by rule 9 and no glowcap stand, before and after stepping; the
//! capgnawer's dark food gate (the background checks' `dark_food` row) asks rule 9; the
//! arrival meter's glowcap column and a capgnawer arrival on it.
//!
//! Every knob a test reads is set here. Expectations are worked from the plan: rule 9's
//! capacity `k_litter · litter + k_wood · wood + dark_capacity_per_m2 · area · darkness`, the
//! meter's glowcap column `caps_built + graze_fraction · myc_grown`, and the arrival's
//! readiness arithmetic (`share · production ≥ group · take`).

use std::cell::{Cell, RefCell};

use cubarium_voxel::{Command, Config, Material, Topology, World};
use cubarium_voxel_fauna::arrival::ArrivalState;
use cubarium_voxel_fauna::{ArrivalMode, Fauna, FaunaConfig, Food, Founder};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site, Species};
use cubarium_voxel_sim::found::LayerConfig;
use cubarium_voxel_sim::found::checks::{self, CheckWatch};
use cubarium_voxel_sim::habitat::{self, FoundingWatch, PreRoll};
use cubarium_voxel_sim::params::Params;
use cubarium_voxel_sim::arrival;

const DARK_SKY_FULL: f64 = 0.1;
const DARK_SKY_MAX: f64 = 0.45;

/// `width × depth` of wet soil (rows 1..=2, faces at `y = 2`) on bedrock at `voxel_m`, a ring;
/// the columns in `roof` under a rock roof at `y = 4`; the columns in `rock` with a bare rock
/// surface (rows 1..=2 rock, no water).
fn ground(width: u32, depth: u32, voxel_m: f64, roof: std::ops::Range<u32>, rock: std::ops::Range<u32>) -> World {
    let mut w = World::empty(Config { width, height: 8, depth, voxel_m, seed: 61, topology: Topology::Ring, ..Config::default() });
    let fc = w.config().materials.field_capacity(Material::Soil) * w.config().materials.pore_capacity(Material::Soil) * w.config().voxel_volume();
    for z in 0..depth {
        for x in 0..width {
            let xi = i64::from(x);
            w.apply(Command::SetMaterial { x: xi, y: 0, z, material: Material::Bedrock });
            for y in 1..=2 {
                if rock.contains(&x) {
                    w.apply(Command::SetMaterial { x: xi, y, z, material: Material::Rock });
                } else {
                    w.apply(Command::AddWater { x: xi, y, z, volume_m3: fc });
                    w.apply(Command::SetMaterial { x: xi, y, z, material: Material::Soil });
                }
            }
            if roof.contains(&x) {
                w.apply(Command::SetMaterial { x: xi, y: 4, z, material: Material::Rock });
            }
        }
    }
    w
}

fn litter(f: &mut Flora, s: Site, kg: f64) {
    assert!(f.deposit(s, Deposit { kind: DepositKind::Litter, organic: kg, mineral: 0.02 * kg, energy: 2.0 * kg }));
}

fn books_close(f: &Flora, when: &str) {
    let v = f.view();
    for (book, held, expected) in [
        ("organic", v.organic(), v.ledger.expected_organic()),
        ("mineral", v.mineral(), v.ledger.expected_mineral()),
        ("energy", v.energy(), v.ledger.expected_energy()),
    ] {
        assert!((held - expected).abs() <= 1e-9 * held.abs().max(1.0), "{when}: {book} {held} vs expected {expected}");
    }
}

fn no_glowcap_stand(f: &Flora, when: &str) {
    let v = f.view();
    assert!(v.stands.iter().all(|s| s.species != Species::Glowcap), "{when}: a glowcap stand");
    assert!(v.ground.iter().all(|g| g.seed_organic(Species::Glowcap) == 0.0), "{when}: a glowcap seed cohort");
    assert!(v.ground.iter().all(|g| g.sprouting_fungus != Some(Species::Glowcap)), "{when}: a glowcap sprouting");
}

/// A founding table of nothing, at once (no animal arrives later in these tests unless set).
fn quiet_fauna() -> Fauna {
    let mut c = FaunaConfig::placeholder();
    c.founding.reference_land_m2 = 0.0;
    c.founding.arrival.mode = ArrivalMode::AtFounding;
    c.founding.accept_founder_hours = 0.0;
    Fauna::new(c)
}

fn pre_roll(world: &World) -> PreRoll {
    let sites = habitat::support_sites(world);
    PreRoll { wettest: vec![0.0; sites.len()], sites, ..PreRoll::default() }
}

// ------------------------------------------------------------------------ a new world

/// **A new world founds networks on dark and littered ground, none on bare lit rock, and no
/// glowcap stand, then or after stepping.** A 4 m ring at 0.125 m: a roofed stretch
/// (columns 0..8), littered soil (12..18, 3 g a face) and, right beside it, bare rock under
/// the open sky (18..24), so a network disc of `found_radius_m` 0.25 m from the litter's edge
/// reaches rock faces and must leave them. The glowcap's founder knobs are on (before the
/// switch they planted stands on the shaded faces); no other plant or animal is founded.
/// After founding the books close; then three game minutes of plant steps leave no glowcap
/// stand, seed cohort or sprout, and the books still close.
#[test]
fn a_new_world_founds_networks_on_dark_and_littered_ground_and_no_glowcap_stand_ever() {
    const V: f64 = 0.125;
    let (dark, lit, rock) = (0..8u32, 12..18u32, 18..24u32);
    let mut world = ground(32, 8, V, dark.clone(), rock.clone());
    let mut config = FloraConfig::for_voxel_size(V);
    for s in Species::ALL {
        config.species_mut(s).founder_per_m2 = 0.0;
    }
    config.glowcap.founder_per_m2 = 1.0;
    config.glowcap.founder_cap = 64;
    config.glowcap.founder_colony = 1;
    config.glowcap.sun_shade_max = 0.5;
    config.glowcap.dark_founder_share = 0.5;
    config.glowcap.dark_sky_full = DARK_SKY_FULL;
    config.glowcap.dark_sky_max = DARK_SKY_MAX;
    config.mycelium.k_litter = 0.10;
    config.mycelium.dark_capacity_per_m2 = 0.020;
    config.mycelium.found_spacing_m = 0.5;
    config.mycelium.found_radius_m = 0.25;
    config.step_every = 40;
    let mut flora = Flora::new(config);
    for z in 0..8 {
        for x in lit.clone() {
            litter(&mut flora, Site { x, y: 2, z }, 0.003);
        }
    }
    {
        let view = world.view();
        let sky = |x: i64, z: u32| view.sky_visibility(x, 2, z);
        assert!(sky(4, 4) <= DARK_SKY_FULL, "fixture: under the roof is dark");
        assert!(lit.clone().chain(rock.clone()).all(|x| (0..8).all(|z| sky(i64::from(x), z) >= DARK_SKY_MAX)), "fixture: litter and rock lie in the open");
    }
    let mut fauna = quiet_fauna();
    let pre = pre_roll(&world);
    let seeded = habitat::seed_pre_rolled(&mut world, &mut flora, &mut fauna, &pre, [0; Founder::COUNT]);

    assert_eq!(seeded.stands_by_species[Species::Glowcap.index()], 0, "{seeded:?}");
    assert!(seeded.networks > 0, "{seeded:?}");
    no_glowcap_stand(&flora, "after founding");
    let v = flora.view();
    let held: Vec<Site> = v.ground.iter().filter(|g| g.net != 0).map(|g| g.site).collect();
    assert!(held.iter().any(|s| dark.contains(&s.x)), "no network under the roof: {held:?}");
    assert!(held.iter().any(|s| lit.contains(&s.x)), "no network on the litter: {held:?}");
    for g in v.ground.iter().filter(|g| rock.contains(&g.site.x)) {
        assert!(g.myc == 0.0 && g.net == 0, "mycelium on bare lit rock at {:?}: {} kg, net {}", g.site, g.myc, g.net);
    }
    assert_eq!(v.network_ids().count(), seeded.networks, "the count founded is the networks living");
    books_close(&flora, "after founding");

    for _ in 0..(180.0 / cubarium_voxel::DT) as u64 {
        world.advance_tick();
        flora.step_clocked(&mut world, 1);
    }
    no_glowcap_stand(&flora, "after three minutes");
    books_close(&flora, "after three minutes");
}

// ------------------------------------------------------------------ the dark food gate

/// Stops the background checks once the dark food check has run, recording what started.
#[derive(Default)]
struct UpToDarkFood {
    asked: Cell<u32>,
    started: RefCell<Vec<String>>,
}

impl FoundingWatch for UpToDarkFood {
    fn go_on(&self) -> bool {
        let n = self.asked.get();
        self.asked.set(n + 1);
        // Asked before the walk route (0), the dark food (1), then the terrain food (2).
        n < 2
    }
}

impl CheckWatch for UpToDarkFood {
    fn check(&self, name: &str, _k: usize, _of: usize) {
        self.started.borrow_mut().push(name.to_string());
    }
}

/// Whether the background checks post a `dark_food` row for this world and these layers, and
/// how many networks rule 9 founds on the same bare world with the same plant config.
fn gate_and_rule_9(world: &World, layers: &LayerConfig, capgnawers: usize) -> (bool, usize) {
    let (flora, fauna) = layers.layers();
    let mut counts = [0; Founder::COUNT];
    counts[Founder::Capgnawer.index()] = capgnawers;
    let watch = UpToDarkFood::default();
    let mut rows = Vec::new();
    let _ = checks::background(world, &flora, &fauna, layers, counts, &watch, &mut |r| rows.push(r));
    assert!(watch.started.borrow().iter().any(|n| n == "dark_food"), "the dark food check ran: {:?}", watch.started.borrow());
    let refused = rows.iter().any(|r| r.check == "dark_food");
    let mut bare = Flora::in_world(world, layers.flora.clone());
    (refused, bare.found_mycelium(world))
}

/// **The capgnawer's food gate passes where rule 9 would found a network and refuses where it
/// would found none.** A 4 m × 2 m ring at 0.25 m, bare wet soil, with or without a rock roof
/// over its first 2 m. Each case is checked against `found_mycelium` on the same bare world:
/// - roofed: dark faces have capacity `0.02 · 0.25² > 0`: rule 9 founds, the gate passes;
/// - open: no face has capacity: none, refused;
/// - a narrow roof (two columns) that leaves every face some sky but some under
///   `dark_sky_max`, with the glowcap stand's old shade bound `sun_shade_max` at 0 (the old
///   gate, `sky ≤ sun_shade_max`, would refuse): passes, since rule 9 does not read it;
/// - open with `sun_shade_max` 1 (the old gate would pass): still refused;
/// - roofed with `dark_capacity_per_m2` 0: a dark bare face has no capacity, so rule 9 founds
///   none and the gate refuses;
/// - open, no capgnawer wanted: no row (the gate is the capgnawer's).
#[test]
fn the_capgnawer_food_gate_passes_exactly_where_rule_9_founds() {
    let base = |voxel_m: f64| {
        let mut l = LayerConfig::new(&Params::defaults(), voxel_m);
        l.flora.glowcap.dark_sky_full = DARK_SKY_FULL;
        l.flora.glowcap.dark_sky_max = DARK_SKY_MAX;
        l.flora.mycelium.dark_capacity_per_m2 = 0.020;
        l
    };
    const V: f64 = 0.25;
    let roofed = ground(16, 8, V, 0..8, 0..0);
    let open = ground(16, 8, V, 0..0, 0..0);
    assert!(roofed.view().sky_visibility(4, 2, 4) <= DARK_SKY_FULL, "fixture: the roof makes dark ground");
    let narrow = ground(16, 8, V, 0..2, 0..0);
    {
        let view = narrow.view();
        let skies: Vec<f64> = habitat::support_sites(&narrow).iter().map(|s| view.sky_visibility(i64::from(s.x), s.y, s.z)).collect();
        let min = skies.iter().copied().fold(f64::INFINITY, f64::min);
        assert!(min > 0.0 && min < DARK_SKY_MAX, "fixture: the narrow roof shades without full dark: least sky {min}");
    }

    let cases: [(&str, &World, Box<dyn Fn(&mut LayerConfig)>, bool); 5] = [
        ("roofed", &roofed, Box::new(|_| {}), true),
        ("open", &open, Box::new(|_| {}), false),
        ("narrow roof, no shade bound", &narrow, Box::new(|l| l.flora.glowcap.sun_shade_max = 0.0), true),
        ("open, any shade", &open, Box::new(|l| l.flora.glowcap.sun_shade_max = 1.0), false),
        ("roofed, no dark capacity", &roofed, Box::new(|l| l.flora.mycelium.dark_capacity_per_m2 = 0.0), false),
    ];
    for (name, world, tweak, founds) in cases {
        let mut layers = base(V);
        tweak(&mut layers);
        let (refused, networks) = gate_and_rule_9(world, &layers, 1);
        assert_eq!(networks > 0, founds, "{name}: rule 9 founded {networks}");
        assert_eq!(refused, !founds, "{name}: the gate {} where rule 9 founds {networks}", if refused { "refused" } else { "passed" });
    }
    let (refused, _) = gate_and_rule_9(&open, &base(V), 0);
    assert!(!refused, "no capgnawer wanted, no dark food refusal");
}

// ---------------------------------------------------------------- the arrival meter

/// **The meter's glowcap column is the troops' caps built plus `graze_fraction` of the
/// mycelium grown**, with `graze_fraction` 0.25 so that a column counting the caps at the
/// graze share, or all of the mycelium, or the standing mycelium, reads differently. A
/// littered wet 1.5 m square at 0.125 m grows for two minutes with knobs that bring a troop
/// up within them (no wet spell needed, store cap a quarter of the mass, fast fruiting,
/// caps built at the flush). Every other species' column is the ledger's own.
#[test]
fn the_meter_s_glowcap_column_is_caps_built_plus_the_graze_share_of_mycelium_grown() {
    const V: f64 = 0.125;
    const N: u32 = 12;
    const GRAZE: f64 = 0.25;
    let mut world = ground(N, N, V, 0..0, 0..0);
    let mut config = FloraConfig::for_voxel_size(V);
    let m = &mut config.mycelium;
    m.graze_fraction = GRAZE;
    m.found_spacing_m = 0.5;
    m.found_radius_m = 0.25;
    m.flush_wet = 0.0;
    m.flush_wet_s = 0.0;
    m.store_cap_share = 0.25;
    m.troop_min_kg = 1e-6;
    m.troop_rise_s = 0.0;
    m.fruit_per_s = 0.02;
    config.step_every = 40;
    let mut flora = Flora::in_world(&world, config);
    for z in 0..N {
        for x in 0..N {
            litter(&mut flora, Site { x, y: 2, z }, 0.003);
        }
    }
    assert!(flora.found_mycelium(&world) > 0, "fixture: networks");
    for _ in 0..(120.0 / cubarium_voxel::DT) as u64 {
        world.advance_tick();
        flora.step_clocked(&mut world, 1);
    }
    let l = flora.view().ledger.clone();
    let standing: f64 = flora.view().ground.iter().map(|g| g.myc).sum();
    assert!(l.caps_built > 0.0, "fixture: a troop came up: {}", l.caps_built);
    assert!(l.myc_grown > 0.0, "fixture: the mycelium grew");
    assert!((standing - l.myc_grown).abs() > 1e-6 * standing, "fixture: grown and standing differ");
    let meter = arrival::meter_now(&flora, 7.0);
    let g = Species::Glowcap.index();
    let want = l.foliage_built[g] + l.caps_built + GRAZE * l.myc_grown;
    let got = meter.foliage_built[g];
    assert!((got - want).abs() <= 1e-12 * want, "glowcap column {got} vs {want} (caps {}, grown {})", l.caps_built, l.myc_grown);
    for s in Species::ALL.into_iter().filter(|&s| s != Species::Glowcap) {
        assert_eq!(meter.foliage_built[s.index()], l.foliage_built[s.index()], "{s:?}'s column");
    }
    assert_eq!(meter.at_s, 7.0);
}

/// **Capgnawers arrive once the glowcap's supply covers their need.** A 9 m square at 1 m
/// with a roofed half (dark ground: rule 9 founds networks there). The capgnawer alone is on
/// the roster, by capacity: a group of 2, founding count 5, its costs set by hand: upkeep
/// `M` a second of body mass awake and asleep, no movement cost, no breeding, cap tissue its
/// only food at yield 0.5, a fifth spilt. Its need a year is then `G · M · b · Y / 0.5 / 0.8
/// = 2.5 · G · M · b · Y`. The meter's last reading is set a day back with only the glowcap
/// column lower by `X`, so the glowcap's production is `X · Y / D` a year and its supply at a
/// take share of 0.2 is `0.2 · X · Y / D`; `X` is chosen as `g` times the need.
/// - `g` = 0.9: pending, supply and need recorded, no body;
/// - `g` = 1.6: arrives, `floor(1.6 · 2) = 3` bodies.
#[test]
fn capgnawers_arrive_once_the_glowcap_supply_covers_their_need() {
    const M: f64 = 1e-6;
    const SHARE: f64 = 0.2;
    const G: usize = 2;
    let gnawer = Founder::Capgnawer;
    let run = |g: f64| {
        let mut world = ground(9, 9, 1.0, 0..5, 0..0);
        let mut fc = FloraConfig::for_voxel_size(1.0);
        for s in Species::ALL {
            fc.species_mut(s).founder_per_m2 = 0.0;
        }
        fc.glowcap.dark_sky_full = DARK_SKY_FULL;
        fc.glowcap.dark_sky_max = DARK_SKY_MAX;
        fc.mycelium.dark_capacity_per_m2 = 0.020;
        fc.mycelium.found_spacing_m = 2.0;
        fc.mycelium.found_radius_m = 1.0;
        let mut flora = Flora::new(fc);
        let mut cfg = FaunaConfig::default();
        for f in Founder::ALL {
            cfg.founders[f.index()].founding_count = 0;
        }
        let p = &mut cfg.founders[gnawer.index()];
        p.founding_count = 5;
        p.arrival_group = G;
        p.core.maintenance_per_s = M;
        p.motor_respiration_per_s = 0.0;
        p.sleep_upkeep = 1.0;
        p.core.reproduction.breeds = false;
        p.yield_by_food = [0.0; Food::COUNT];
        p.yield_by_food[Food::CapTissue.index()] = 0.5;
        p.bite_spill_fraction = 0.2;
        let b = p.core.body_max;
        cfg.founding.reference_land_m2 = 0.0;
        let a = &mut cfg.founding.arrival;
        a.mode = ArrivalMode::ByCapacity;
        a.plant_take_share = SHARE;
        a.sustain_days = 0.0;
        a.check_days = 1.0;
        a.fill = true;
        a.rearrive = false;
        let mut fauna = Fauna::new(cfg);
        let pre = pre_roll(&world);
        let mut counts = [0; Founder::COUNT];
        counts[gnawer.index()] = 5;
        let seeded = habitat::seed_pre_rolled(&mut world, &mut flora, &mut fauna, &pre, counts);
        assert!(seeded.networks > 0, "fixture: rule 9 founded the capgnawer's food: {seeded:?}");
        no_glowcap_stand(&flora, "fixture");
        let r = *fauna.arrivals().of(gnawer);
        assert_eq!((r.state, r.group, r.ceiling), (ArrivalState::Pending, G, 5), "fixture: {r:?}");
        assert!(fauna.view().animals.iter().all(|a| a.founder != Some(gnawer)), "fixture: none placed at founding");

        let clocks = world.config().ecology_clocks();
        let (day, year) = (clocks.day_s, clocks.bio_year_s);
        let need = G as f64 * 2.5 * M * b * year;
        let x = g * need * day / (SHARE * year);
        let now = arrival::now_s(&world);
        let mut m = arrival::meter_now(&flora, now - day);
        m.foliage_built[Species::Glowcap.index()] -= x;
        fauna.arrivals_mut().meter = m;
        fauna.arrivals_mut().next_check_s = Some(now);
        let out = arrival::check(&world, &mut flora, &mut fauna);
        let r = *fauna.arrivals().of(gnawer);
        let close = |a: f64, b: f64| (a - b).abs() <= 1e-9 * b.abs();
        assert!(close(r.need_kg_yr, need), "need {} vs hand {need}", r.need_kg_yr);
        assert!(close(r.supply_kg_yr, g * need), "supply {} vs hand {}", r.supply_kg_yr, g * need);
        let bodies = fauna.view().animals.iter().filter(|a| a.founder == Some(gnawer)).count();
        (r, bodies, out)
    };

    let (r, bodies, out) = run(0.9);
    assert_eq!(r.state, ArrivalState::Pending, "{r:?}");
    assert_eq!(bodies, 0);
    assert!(out.arrived.is_empty(), "{:?}", out.arrived);

    let (r, bodies, out) = run(1.6);
    assert_eq!(r.state, ArrivalState::Arrived, "{r:?}");
    assert_eq!(r.arrived_units, 3, "floor(1.6 · 2) groups' worth: {r:?}");
    assert_eq!(bodies, 3, "{r:?}");
    assert_eq!(r.arrived_bodies, bodies);
    assert!(out.arrived.contains(&(gnawer, 3)), "{:?}", out.arrived);
}
