//! A bite starts a defence half-life clock independent of growth and weather.
use cubarium_voxel::{Command as Terrain, Config, DT, Material, World};
use cubarium_voxel_flora::{Command, Flora, FloraConfig, Site, Species};

fn setup() -> (World, Flora) {
    let mut world = World::empty(Config { width: 8, depth: 2, height: 5, soil_hold_deg: 0.0, ..Config::default() });
    for x in 0..8 {
        world.apply(Terrain::SetMaterial { x, y: 2, z: 0, material: Material::Soil });
    }
    let mut c = FloraConfig { step_every: 8, plant_slices: 2, plant_slice_tile: 0, ..FloraConfig::default() };
    c.bloomcrown.defence_half_life_s = 8.0 * DT;
    c.bloomcrown.defence_per_bite = 0.5;
    c.bloomcrown.graze_refuge = 0.0;
    (world, Flora::new(c))
}

fn plant(world: &World, flora: &mut Flora, x: u32) -> Site {
    let site = Site { x, y: 2, z: 0 };
    let wood = flora.config().bloomcrown.wood_max;
    assert!(flora.apply(world, Command::SeedOnFace { site, species: Species::Bloomcrown, wood }));
    flora.take_foliage(site, 1e-5).unwrap();
    site
}

fn advance(world: &mut World, flora: &mut Flora, to: u64) {
    while world.tick() < to {
        world.advance_tick();
        flora.step_clocked(world, 1);
    }
}

fn charged(flora: &Flora, site: Site, ticks: u64) {
    let actual = flora.view().stand_at(site).unwrap().defence;
    let expected = 0.5 * 0.5_f64.powf(ticks as f64 / 8.0);
    assert!((actual / expected - 1.0).abs() < 1e-12, "{site:?}: {actual} expected {expected} for {ticks} ticks");
}

#[test]
fn mid_clock_birth_in_the_other_band() {
    let (mut world, mut flora) = setup();
    plant(&world, &mut flora, 1);
    advance(&mut world, &mut flora, 8);
    let late = plant(&world, &mut flora, 6);
    advance(&mut world, &mut flora, 12);
    charged(&flora, late, 4);
}

#[test]
fn uneven_bands_becoming_one_keep_their_elapsed_ticks() {
    let (mut world, mut flora) = setup();
    let sites = [1, 6].map(|x| plant(&world, &mut flora, x));
    advance(&mut world, &mut flora, 12);
    flora.replace_config(FloraConfig { step_every: 7, plant_slices: 1, ..flora.config().clone() }).unwrap();
    advance(&mut world, &mut flora, 14);
    for site in sites {
        charged(&flora, site, 14);
    }
}

#[test]
fn every_visit_accounts_for_lived_ticks_through_churn_and_reload() {
    let (mut world, mut flora) = setup();
    let sites = [0, 3, 4, 7].map(|x| plant(&world, &mut flora, x));
    let mut previous = [0; 4];
    for t in 1..=96 {
        // None of the requested periods divides this tick. With immediate
        // rephasing x=0 (band zero) would miss every visit for 80 ticks.
        let (every, slices) = if t > 80 {
            (1, 1)
        } else if t % 2 != 0 {
            (2, 1)
        } else if t % 5 != 0 {
            (5, 3)
        } else if t % 7 != 0 {
            (7, 2)
        } else {
            (3, 2)
        };
        flora.replace_config(FloraConfig { step_every: every, plant_slices: slices, ..flora.config().clone() }).unwrap();
        if t == 39 {
            world = cubarium_voxel::snapshot::decode(&cubarium_voxel::snapshot::encode(&world)).unwrap();
            flora = cubarium_voxel_flora::snapshot::decode_in_world(&cubarium_voxel_flora::snapshot::encode(&flora), &world).unwrap();
        }
        advance(&mut world, &mut flora, t);
        for (i, &site) in sites.iter().enumerate() {
            let at = flora.view().stand_at(site).unwrap().last_step_tick;
            assert!(at == previous[i] || at == t);
            assert!(t - at < 14, "two full traversals passed without a visit at {site:?}");
            charged(&flora, site, at);
            previous[i] = at;
        }
    }
    assert_eq!(previous, [96; 4]);
}

fn funded_config(mut c: FloraConfig) -> FloraConfig {
    c.bloomcrown.donor_min = 0.1;
    c.bloomcrown.donor_reserve_floor = 0.0;
    c.bloomcrown.seed_mass = 1;
    c.bloomcrown.alive_min = 0.125;
    c.bloomcrown.wood_max = 8.0;
    c.bloomcrown.reserve_cap = 2.0;
    c.bloomcrown.propagule_split = [0.5, 0.25, 0.25];
    c.bloomcrown.propagule_rate = 12.0;
    c.bloomcrown.clonal_share = 0.0;
    c.bloomcrown.dispersal = cubarium_voxel_flora::Dispersal::Drop;
    c.bloomcrown.hop = 1;
    c.bloomcrown.establish_water_min = 0.0;
    c.bloomcrown.establish_saturated_max = 1.0;
    c.bloomcrown.establish_light_min = 0.0;
    c.bloomcrown.establish_light_margin = 0.0;
    c
}

#[test]
fn funded_donor_revisited_in_the_same_clock_holds_the_second_package() {
    let (mut world, initial) = setup();
    let c = funded_config(initial.config().clone());
    for x in 0..8 {
        world.apply(Terrain::SetMaterial { x, y: 2, z: 1, material: Material::Soil });
    }
    let mut flora = Flora::new(c);
    let site = plant(&world, &mut flora, 3);
    advance(&mut world, &mut flora, 8);
    assert_eq!(flora.deliveries().len(), 1);
    flora.replace_config(FloraConfig { plant_slices: 4, ..flora.config().clone() }).unwrap();
    flora = cubarium_voxel_flora::snapshot::decode_in_world(&cubarium_voxel_flora::snapshot::encode(&flora), &world).unwrap();
    advance(&mut world, &mut flora, 10);
    charged(&flora, site, 10);
    assert!(flora.view().stand_at(site).unwrap().parcel >= flora.config().bloomcrown.propagule_package());
    assert!(flora.deliveries().is_empty());
    advance(&mut world, &mut flora, 18);
    assert!(flora.deliveries().iter().any(|d| d.origin == site));
}

#[test]
fn vine_rooted_between_visits_counts_only_lived_dry_time() {
    use cubarium_voxel_flora::{Face, FaceDir, VineSeed};
    let (mut world, initial) = setup();
    let mut c = initial.config().clone();
    c.latticevine.dry_water = 0.5;
    c.latticevine.wet_water = 0.75;
    let mut flora = Flora::new(c);
    world.apply(Terrain::SetMaterial { x: 7, y: 3, z: 0, material: Material::Rock });
    advance(&mut world, &mut flora, 8);
    let id = flora.seed_vine(&world, VineSeed { root: Site { x: 6, y: 2, z: 0 },
        first: Face::new(7, 3, 0, FaceDir::NegX), reserve: 10.0, lineage: None }).unwrap();
    advance(&mut world, &mut flora, 12);
    let vine = flora.view().cover.vine(id).unwrap();
    assert_eq!(vine.dry_s, 4.0 * DT);
}

#[test]
fn play_speed_selects_the_period_and_keeps_the_tier_on_reload() {
    let (mut world, initial) = setup();
    let mut flora = Flora::new(FloraConfig { step_every: 2, step_every_2x: 3, step_every_3x: 5,
        plant_slices: 1, ..initial.config().clone() });
    let site = plant(&world, &mut flora, 0);
    for (speed, start, end, period) in [(1.0, 1, 6, 2), (2.5, 7, 15, 3), (3.0, 16, 25, 5), (0.5, 26, 32, 2)] {
        flora.apply_play_speed(speed);
        for t in start..=end {
            if t == 18 {
                flora = cubarium_voxel_flora::snapshot::decode_in_world(&cubarium_voxel_flora::snapshot::encode(&flora), &world).unwrap();
            }
            let previous = flora.view().stand_at(site).unwrap().last_step_tick;
            advance(&mut world, &mut flora, t);
            let expected = if t % period == 0 { t } else { previous };
            assert_eq!(flora.view().stand_at(site).unwrap().last_step_tick, expected);
            charged(&flora, site, expected);
        }
    }
}

#[test]
fn cross_band_runner_and_germinating_seed_start_at_their_own_births() {
    use cubarium_voxel::weather::{DayClock, DayMode};
    for runner in [true, false] {
        let mut world = World::empty(Config { width: 2, depth: 1, height: 5,
            day: DayClock { mode: DayMode::Off, ..DayClock::default() }, soil_hold_deg: 0.0, ..Config::default() });
        // Only two supports, one on either side of the band boundary.
        for x in [0, 1] {
            world.apply(Terrain::SetMaterial { x, y: 2, z: 0, material: Material::Soil });
        }
        let mut c = funded_config(FloraConfig { step_every: 8, plant_slices: 2, plant_slice_tile: 0,
            ..FloraConfig::default() }.drop_seeds_checked_each_tick());
        c.bloomcrown.clonal_share = if runner { 1.0 } else { 0.0 };
        c.bloomcrown.runner_reach = 1;
        c.bloomcrown.seed_attrition_per_s = 0.0;
        c.bloomcrown.defence_per_bite = 0.5;
        c.bloomcrown.defence_half_life_s = 8.0 * DT;
        c.bloomcrown.graze_refuge = 0.0;
        let mut flora = Flora::new(c);
        plant(&world, &mut flora, 0);
        advance(&mut world, &mut flora, 8);
        let receipt = flora.deliveries().first().expect("the only landing is across the boundary");
        let child = Site { x: 1, y: 2, z: 0 };
        assert_eq!(receipt.recipient, child);
        assert_eq!(receipt.via, if runner { cubarium_voxel_flora::Via::Runner } else { cubarium_voxel_flora::Via::Seed });
        let birth = if runner { 8 } else { 12 };
        advance(&mut world, &mut flora, birth);
        let seedling = flora.view().stand_at(child).unwrap();
        assert_eq!(seedling.last_step_tick, birth);
        assert_eq!(seedling.parcel, 0.0);
        flora.take_foliage(child, 1e-5).unwrap();
        let due = if runner { 12 } else { 20 };
        advance(&mut world, &mut flora, due);
        charged(&flora, child, due - birth);
    }
}
