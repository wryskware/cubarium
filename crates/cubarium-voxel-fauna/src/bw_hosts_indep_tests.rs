use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config, DT, Material, World, statecodec, ticks_at_least_one};
use cubarium_voxel_flora::{
    Command as FloraCommand, Face, FaceDir, Flora, FloraConfig, Site, Species as Plant, Stand, VineSeed,
};

use crate::larva::{self, Cohort, LarvaHost, LayingSample};
use crate::{Command, Fauna, Founder, Pose, Scripted, StartingStores, colony, snapshot};

const BW: Founder = Founder::Bellwing;
const V: f64 = 0.25;
const WIDTH: u32 = 20;
const Z: u32 = 4;
const CROWN: Site = Site { x: 0, y: 2, z: Z };

fn world() -> World {
    let mut world = World::empty(Config {
        width: WIDTH, depth: 8, height: 40, voxel_m: V, seed: 13,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        soil_hold_deg: 0.0,
        ..Config::default()
    });
    for x in 0..i64::from(WIDTH) {
        world.apply(WorldCommand::SetMaterial { x, y: 2, z: Z, material: Material::Soil });
    }
    world
}

fn crown(flora: &mut Flora, world: &World, site: Site) -> LarvaHost {
    let wood = flora.config().vaulttree.wood_max;
    assert!(flora.apply(world, FloraCommand::SeedOnFace { site, species: Plant::Vaulttree, wood }));
    LarvaHost::Stand(flora.view().stand_at(site).unwrap().id)
}

fn vine(flora: &mut Flora, world: &mut World) -> (LarvaHost, Site, Face) {
    world.apply(WorldCommand::SetMaterial { x: 4, y: 3, z: Z, material: Material::Rock });
    let root = Site { x: 3, ..CROWN };
    let first = Face::new(4, 3, Z, FaceDir::NegX);
    let id = flora.seed_vine(world, VineSeed { root, first, reserve: 1.0, lineage: None }).unwrap();
    (LarvaHost::Vine(id), root, first)
}

fn close(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() <= 1e-10 * want.abs().max(1.0), "{what}: got {got}, expected {want}");
}

fn stock(fauna: &Fauna, n: f64, age_s: f64) -> Cohort {
    let sc = fauna.config().founder(BW).core;
    let organic = n * sc.reproduction.egg_organic;
    Cohort {
        count: n, organic, mineral: sc.n_tissue * organic, energy: sc.energy_density * organic,
        age_s, unfed_s: 0.0, mother: None,
        dose: 0.0,
    }
}

fn field_tick(fauna: &mut Fauna, world: &World, flora: &mut Flora) {
    fauna.tick += ticks_at_least_one(fauna.config().founder(BW).larva.unwrap().step_s);
    let mut born = Vec::new();
    fauna.lane(|cx| larva::step_field(cx, &world.view(), flora, &mut born));
    assert!(born.is_empty(), "fixture ends before emergence");
}

fn foliage_capacity(flora: &Flora, stand: &Stand) -> f64 {
    flora.config().species(stand.species).alpha * stand.wood
}

fn check_cover(fauna: &Fauna, host: LarvaHost, fullness: f64) {
    let t = fauna.config().founder(BW).larva.unwrap();
    let h = fauna.view().larvae.host(host).expect("the original host id");
    close(h.crown_fullness, fullness, "host fullness");
    let hidden = if matches!(host, LarvaHost::Vine(_)) { 0.0 } else { t.cover_full * fullness.powf(t.cover_shape) };
    close(larva::exposed(fauna.config(), h), 1.0 - hidden, "fraction an eater can find");
}

#[test]
fn introduced_cover_follows_external_leaf_removal() {
    let world = world();
    let mut flora = Flora::new(FloraConfig::default());
    let host = crown(&mut flora, &world, CROWN);
    let cap = foliage_capacity(&flora, flora.view().stand_at(CROWN).unwrap());
    let mut config = crate::larva::insect_config();
    let phys = &mut config.founders[BW.index()];
    let t = phys.larva.as_mut().unwrap();
    t.cover_full = 0.6;
    t.cover_shape = 2.0;
    phys.core.reproduction.incubation_s = 3.0 * t.step_s.max(DT);
    let mut fauna = Fauna::new(config);

    flora.take_foliage_by_insects(CROWN, cap * 0.25).unwrap();
    fauna.introduce_larvae_on(&flora, BW, host, CROWN, None, stock(&fauna, 1.0, 0.0));
    check_cover(&fauna, host, 0.75);
    flora.take_foliage_by_insects(CROWN, cap * 0.25).unwrap();
    field_tick(&mut fauna, &world, &mut flora);
    check_cover(&fauna, host, 0.5);
    assert_eq!(fauna.view().ledger.larva.leaf_vaulttree, 0.0, "unhatched eggs ate no leaf");
}

#[test]
fn existing_host_survives_displacement_to_the_understorey() {
    let world = world();
    let mut fc = FloraConfig::default();
    fc.bloomcrown.crown_height_m = [4.0; 2];
    fc.vaulttree.crown_height_m = [2.0; 2];
    let mut flora = Flora::new(fc);
    let host = crown(&mut flora, &world, CROWN);
    let mut cfg = crate::larva::insect_config();
    let t = cfg.founders[BW.index()].larva.as_mut().unwrap();
    t.death_per_s = 0.0;
    t.crowd_death_per_s = 0.0;
    let mut fauna = Fauna::new(cfg);
    let inc = fauna.config().founder(BW).core.reproduction.incubation_s;
    fauna.introduce_larvae_on(&flora, BW, host, CROWN, None, stock(&fauna, 2.0, inc));
    let cap = foliage_capacity(&flora, flora.view().stand_at(CROWN).unwrap());
    flora.take_foliage_by_insects(CROWN, cap * 0.25).unwrap();
    let wood = flora.config().bloomcrown.wood_max;
    assert!(flora.apply(&world, FloraCommand::SeedBeneath { site: CROWN, species: Plant::Bloomcrown, wood }));
    let under = *flora.view().understorey_at(CROWN).unwrap();
    let top = *flora.view().stand_at(CROWN).unwrap();
    assert_eq!(LarvaHost::Stand(under.id), host, "fixture moved the host from Plant to Under");

    field_tick(&mut fauna, &world, &mut flora);
    let leaf = flora.view().understorey_at(CROWN).unwrap().foliage;
    assert!(leaf < under.foliage, "larvae must eat from the displaced host");
    assert_eq!(flora.view().stand_at(CROWN).unwrap().foliage, top.foliage);
    check_cover(&fauna, host, leaf / cap);
    let av = fauna.view();
    assert_eq!(av.larvae.host(host).unwrap().count(), 2.0);
    assert_eq!(av.ledger.larva.died_host, 0.0);
    close(av.ledger.larva.leaf_vaulttree, under.foliage - leaf, "host leaf booked");

    assert!(flora.apply(&world, FloraCommand::Clear { x: 0, z: Z }));
    assert_ne!(crown(&mut flora, &world, CROWN), host);
    field_tick(&mut fauna, &world, &mut flora);
    assert!(fauna.view().larvae.host(host).is_none());
    assert_eq!(fauna.view().ledger.larva.died_host, 2.0);
}

fn adult(fauna: &mut Fauna, world: &World, x: f64, y_m: f64) -> u64 {
    let pose = Pose { x, z: (f64::from(Z) + 0.5) * V, y_m, heading_rad: 0.0 };
    assert!(fauna.apply(world, Command::IntroduceAloft { pose, founder: BW, stores: StartingStores::FULL }));
    let id = fauna.animals()[0].id;
    assert!(fauna.set_controller(id, Box::new(Scripted::new(Vec::new()))));
    id
}

fn found(world: &World, flora: &Flora, share: f64) -> Fauna {
    let mut cfg = crate::larva::insect_config();
    let t = cfg.founders[BW.index()].larva.as_mut().unwrap();
    t.vaulttree_share = share;
    t.founding_hosts = 2;
    t.cohorts_max = 1;
    let mut fauna = Fauna::new(cfg);
    adult(&mut fauna, world, 3.5 * V, 1.25);
    let n = fauna.found_larvae(world, flora, BW);
    let av = fauna.view();
    assert!(n > 0.0);
    close(av.larvae.count_of(BW), n, "founded count in field");
    close(av.ledger.larva.founded, n, "founded count in ledger");
    close(av.ledger.larva.founded_in.organic, av.larvae.organic(), "founded mass in ledger");
    fauna
}

#[test]
fn founding_selects_host_kinds_and_gives_cover_immediately() {
    let mut world = world();
    let mut flora = Flora::new(FloraConfig::default());
    let tree = crown(&mut flora, &world, CROWN);
    let (vine, _, _) = vine(&mut flora, &mut world);
    let cap = foliage_capacity(&flora, flora.view().stand_at(CROWN).unwrap());
    flora.take_foliage_by_insects(CROWN, cap * 0.25).unwrap();
    for (share, on_tree, on_vine) in [(0.0, false, true), (0.5, true, true), (1.0, true, false)] {
        let fauna = found(&world, &flora, share);
        let field = fauna.view().larvae;
        assert_eq!(field.host(tree).is_some(), on_tree, "tree occupancy at share {share}");
        assert_eq!(field.host(vine).is_some(), on_vine, "vine occupancy at share {share}");
        if on_tree {
            check_cover(&fauna, tree, 0.75);
        }
        if on_vine {
            check_cover(&fauna, vine, 0.0);
        }
    }
}

#[test]
fn founding_keeps_count_and_mass_when_both_host_kinds_are_allowed() {
    let mut world = world();
    let mut flora = Flora::new(FloraConfig::default());
    crown(&mut flora, &world, CROWN);
    vine(&mut flora, &mut world);
    let budget = |share| {
        let ledger = found(&world, &flora, share).view().ledger.larva;
        [ledger.founded, ledger.founded_in.organic]
    };
    let crowns = budget(1.0);
    let vines = budget(0.0);
    let mixed = budget(0.5);
    for (share, got) in [(0.0, vines), (0.5, mixed)] {
        assert!(
            // The budget is survivors at emergence (`founding_emerge_per_h`), the same at every share.
            // The cohorts of each host are aged by its phase in the leaf order, so the counts founded
            // differ in the fourth digit and their mass by about 2 % between one host and two (parent,
            // 2026-11-23): held to 5 %.
            got.iter().zip(crowns).all(|(got, want)| (got - want).abs() <= 5e-2 * want.abs()),
            "count and organic mass at share {share}: {got:?}, required {crowns:?} within 5 % from the same founding budget",
        );
    }
}

#[test]
fn freshly_loaded_reach_keeps_the_crown_area_and_wrapped_buckets() {
    let world = world();
    let mut flora = Flora::new(FloraConfig::default());
    let home = crown(&mut flora, &world, CROWN);
    let across = Site { x: WIDTH - 1, ..CROWN };
    let far = Site { x: 7, ..CROWN };
    let mut cfg = crate::larva::insect_config();
    cfg.colony.forage_m = 2.0 * V;
    let workers = cfg.colony.world_found_workers;
    let area_per_leaf = cfg.colony.leaf_m2_per_foliage;
    let mut fauna = Fauna::new(cfg);
    fauna.introduce_colony(&world, &flora, home, colony::ColonyStart { workers, pool_workers: 0.0 }).unwrap();
    for (site, n) in [(across, 3.0), (far, 5.0)] {
        let host = crown(&mut flora, &world, site);
        fauna.introduce_larvae_on(&flora, BW, host, site, None, stock(&fauna, n, 0.0));
    }
    let cap = foliage_capacity(&flora, flora.view().stand_at(far).unwrap());
    flora.take_foliage_by_insects(far, cap * 0.25).unwrap();
    let fv = flora.view();
    let area = [CROWN, across, far].iter().map(|&s| fv.edible_foliage(fv.stand_at(s).unwrap())).sum::<f64>()
        * area_per_leaf / 3.0;
    assert!(area > 0.0);
    let restored = snapshot::decode(&snapshot::encode(&fauna)).unwrap();
    assert!(fauna.world_geometry.is_some() && restored.world_geometry.is_none());
    for state in [&fauna, &restored] {
        let r = colony::reach_census(state, &fv, world.config());
        assert_eq!([r.in_tree, r.out_tree, r.in_vine, r.out_vine], [3.0, 5.0, 0.0, 0.0]);
        close(r.mean_crown_m2, area, "three crowns' mean edible area");
    }
}

fn laying_adult(world: &World) -> (Fauna, u64) {
    let mut cfg = crate::larva::insect_config();
    let bw = &mut cfg.founders[BW.index()];
    let t = bw.larva.as_mut().unwrap();
    t.vaulttree_share = 1.0;
    t.lay_reach_m = 1.0;
    t.step_s = 40.0 * DT;
    let flight = bw.flight.as_mut().unwrap();
    flight.nest_search_m = 2.0;
    flight.band_max_m = 15.0;
    let rule = &mut bw.core.reproduction;
    rule.surplus_hold_s = DT;
    rule.birth_interval_s = 80.0 * DT;
    rule.clutch_hold_max_s = 0.0;
    rule.nest_radius_m = 0.0;
    let mut fauna = Fauna::new(cfg);
    let id = adult(&mut fauna, world, (f64::from(WIDTH) - 0.5) * V, 1.25);
    (fauna, id)
}

fn check_sample(sample: LayingSample, clutches: u64, distance_m: f64, held: u64) {
    assert_eq!((sample.clutches, sample.held), (clutches, held), "{sample:?}");
    close(sample.distance_m, distance_m, "sum of horizontal metres");
}

#[test]
fn a_waiting_adult_is_counted_once_in_each_sampled_interval() {
    let world = world();
    let (mut fauna, id) = laying_adult(&world);
    let mut flora = Flora::new(FloraConfig::default());
    crown(&mut flora, &world, Site { x: 9, ..CROWN });
    fauna.step(&world, &mut flora);
    assert!(fauna.larva_laying.is_none(), "collection is opt-in");
    check_sample(fauna.sample_larva_laying(), 0, 0.0, 0);
    for _ in 0..2 {
        for _ in 0..3 {
            fauna.step(&world, &mut flora);
        }
        check_sample(fauna.sample_larva_laying(), 0, 0.0, 1);
        check_sample(fauna.sample_larva_laying(), 0, 0.0, 0);
    }
    fauna.body_mut(id).reserve = 0.0;
    fauna.step(&world, &mut flora);
    check_sample(fauna.sample_larva_laying(), 0, 0.0, 0);
}

#[test]
fn a_clutch_reports_wrapped_distance_and_cover_without_changing_the_world() {
    let world = world();
    let (mut sampled, id) = laying_adult(&world);
    let (mut control, _) = laying_adult(&world);
    let mut flora = Flora::new(FloraConfig::default());
    let mut other_flora = Flora::new(FloraConfig::default());
    check_sample(sampled.sample_larva_laying(), 0, 0.0, 0);
    sampled.step(&world, &mut flora);
    control.step(&world, &mut other_flora);
    check_sample(sampled.sample_larva_laying(), 0, 0.0, 1);
    let host = crown(&mut flora, &world, CROWN);
    crown(&mut other_flora, &world, CROWN);
    let cap = foliage_capacity(&flora, flora.view().stand_at(CROWN).unwrap());
    for layer in [&mut flora, &mut other_flora] {
        layer.take_foliage_by_insects(CROWN, cap * 0.25).unwrap();
    }
    for tick in 0..4 {
        sampled.step(&world, &mut flora);
        control.step(&world, &mut other_flora);
        let sample = sampled.sample_larva_laying();
        if tick == 0 {
            let a = sampled.view().animal(id).unwrap().pose;
            let dx = f64::from(WIDTH) * V - a.x + 0.5 * V;
            let dz = (f64::from(Z) + 0.5) * V - a.z;
            assert!(dx > 0.0 && dx < V * 2.0, "fixture lays across the seam");
            check_sample(sample, 1, dx.hypot(dz), 0);
            check_cover(&sampled, host, 0.75);
        } else {
            check_sample(sample, 0, 0.0, 0);
        }
    }
    let a = sampled.view();
    let b = control.view();
    assert!(control.larva_laying.is_none());
    assert!(statecodec::encode(&sampled.animals()) == statecodec::encode(&control.animals()), "animals differ");
    assert!(statecodec::encode(a.larvae) == statecodec::encode(b.larvae), "larva fields differ");
    assert!(statecodec::encode(&a.ledger) == statecodec::encode(&b.ledger), "ledgers differ");
    assert!(statecodec::encode(&flora.view().ledger) == statecodec::encode(&other_flora.view().ledger), "flora ledgers differ");
}

#[test]
fn an_adult_that_lays_in_the_interval_is_no_longer_held() {
    let world = world();
    let (mut fauna, _) = laying_adult(&world);
    let mut flora = Flora::new(FloraConfig::default());
    fauna.sample_larva_laying();
    fauna.step(&world, &mut flora);
    crown(&mut flora, &world, CROWN);
    fauna.step(&world, &mut flora);
    let sample = fauna.sample_larva_laying();
    assert_eq!(sample.clutches, 1, "the previously held adult laid");
    assert_eq!(sample.held, 0, "the same adult is now counted as laid");
}

#[test]
fn one_default_field_step_matches_the_full_crown_budget() {
    let world = world();
    let mut flora = Flora::new(FloraConfig::default());
    let host = crown(&mut flora, &world, CROWN);
    let mut fauna = Fauna::new(crate::larva::insect_config());
    let phys = fauna.config().founder(BW);
    let (sc, t) = (phys.core, phys.larva.unwrap());
    let c = stock(&fauna, 1.0, sc.reproduction.incubation_s);
    let before = *flora.view().stand_at(CROWN).unwrap();
    let cap = foliage_capacity(&flora, &before);
    close(before.foliage, cap, "fixture starts at capacity");
    let dt = ticks_at_least_one(t.step_s) as f64 * DT;
    let floor = f64::from(world.config().width * world.config().depth) * V * V;
    let crowd = if t.crowd_per_m2 > 0.0 {
        t.crowd_death_per_s * c.count / (floor * t.crowd_per_m2)
    } else {
        0.0
    };
    let survivors = c.count * (-(t.death_per_s + crowd) * dt).exp();
    let living_mass = c.organic * survivors / c.count;
    let target = sc.body_max * t.emerge_body_fraction * (1.0 + t.emerge_reserve_fraction);
    let growth = living_mass * (target / sc.reproduction.egg_organic).powf(dt / t.period_s) - living_mass;
    let upkeep = living_mass * sc.maintenance_per_s * dt;
    let mineral_per_leaf = before.mineral / before.material();
    let eaten = ((growth + upkeep) / t.foliage_yield).max(growth * sc.n_tissue / mineral_per_leaf);
    assert!(eaten > 0.0 && eaten < flora.view().edible_foliage(&before));
    assert!(living_mass + growth < survivors * target);

    fauna.introduce_larvae_on(&flora, BW, host, CROWN, None, c);
    check_cover(&fauna, host, 1.0);
    field_tick(&mut fauna, &world, &mut flora);
    let av = fauna.view();
    let after = flora.view().stand_at(CROWN).unwrap().foliage;
    close(after, cap - eaten, "foliage left");
    close(av.ledger.larva.leaf_vaulttree, eaten, "leaf eaten");
    close(av.larvae.host(host).unwrap().organic(), living_mass + growth, "larval growth");
    close(av.larvae.host(host).unwrap().count(), survivors, "surviving larvae");
    check_cover(&fauna, host, (cap - eaten) / cap);
}
