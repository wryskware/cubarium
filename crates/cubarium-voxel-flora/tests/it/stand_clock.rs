//! A bite starts a defence half-life clock independent of growth and weather.
use cubarium_voxel::{Command as Terrain, Config, DT, Material, World};
use cubarium_voxel_flora::{Command, Flora, FloraConfig, Site, Species};

fn setup() -> (World, Flora) {
    let mut world = World::empty(Config { width: 8, depth: 2, height: 5, ..Config::default() });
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
