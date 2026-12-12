//! **REVIEW-SIM-FIX: a spread step's crowns between its prep and its end.**
//!
//! The plant step's reads (light, and the animals' reads beside them) run between `prep` and
//! `finish_step` and read the crown cache and its reach index. What must hold: after `prep`,
//! the cache is what a full refresh of the stand list gives ([`Flora::crowns_rebuild_diff`]),
//! whatever `prep` did to the list: here a drowning that leaves the face's plant beneath
//! alone, so it rises to the face's plant place (`step::settle_places`).

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World};

use crate::{Command, FaceLayer, Flora, FloraConfig, Site, Species, Stand};

const TALL: Species = Species::Bloomcrown;
const LOW: Species = Species::Springturf;

/// A soil plain: bedrock at `y = 0`, soil at field capacity at `y = 1..=2`, faces at `y = 2`.
fn plain(width: u32, depth: u32) -> World {
    let config = VoxelConfig { width, height: 10, depth, voxel_m: 0.25, seed: 5, rain_m_per_s: 0.0, topology: Topology::Ring, ..VoxelConfig::default() };
    let mut world = World::empty(config);
    let pore = cubarium_voxel::Materials::DEFAULT.field_capacity(Material::Soil);
    let cap = world.config().materials.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=2u32 {
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: pore * cap });
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

fn face(x: u32, z: u32) -> Site {
    Site { x, y: 2, z }
}

/// Nothing reproduces, spread over two slices of a four-tick clock; the tall species
/// drowns in a few centimetres, the low one never.
fn config() -> FloraConfig {
    let mut c = FloraConfig::default();
    for sp in Species::ALL {
        let s = c.species_mut(sp);
        s.seed_attrition_per_s = 0.0;
        s.propagule_rate = 0.0;
        s.burr_pickup = 0.0;
        s.cure_after_s = 0.0;
    }
    c.species_mut(TALL).drown_depth_m = 0.05;
    c.species_mut(LOW).drown_depth_m = 100.0;
    c.step_every = 4;
    c.plant_slices = 2;
    c.plant_slice_tile = 2;
    c.groundcover_field = false;
    c
}

/// `stand` copied onto `site` in `place` with a new identity, booked as seeded.
fn put(flora: &mut Flora, mut stand: Stand, site: Site, place: FaceLayer) {
    stand.site = site;
    stand.place = place;
    stand.id = flora.ledger.births;
    flora.ledger.births += 1;
    let sc = flora.config.species(stand.species);
    let organic = stand.material();
    flora.ledger.seeded_organic_in += organic;
    flora.ledger.seeded_mineral_in += stand.mineral;
    flora.ledger.seeded_energy_in += sc.energy_density * organic;
    crate::step::insert_sorted(&flora.config.clone(), &mut flora.stands, vec![stand]);
}

/// Site `S` holds a tall plant over a low one beneath it; the whole plain floods deeper than
/// the tall one drowns in. The slice step whose prep drowns it must leave the crowns (and
/// their reach index) as a full refresh gives them: the low plant now holds the face.
#[test]
fn a_drowning_that_raises_the_plant_beneath_leaves_the_crowns_a_full_refresh() {
    let mut world = plain(8, 4);
    let mut flora = Flora::new(config());
    let s = face(1, 1);
    let tall_wood = flora.config.species(TALL).wood_max;
    let low_wood = flora.config.species(LOW).wood_max;
    assert!(flora.apply(&world, Command::SeedOnFace { site: s, species: TALL, wood: tall_wood }));
    // Low plants elsewhere (receivers under the tall crown's reach, and the template).
    for x in 0..8u32 {
        if x != 1 {
            assert!(flora.apply(&world, Command::SeedOnFace { site: face(x, 1), species: LOW, wood: low_wood }));
        }
    }
    let template = *flora.stands.iter().find(|st| st.species == LOW).expect("a low plant");
    put(&mut flora, template, s, FaceLayer::Under);
    crate::step::settle_places_in(&flora.config, &mut flora.stands, &mut flora.ledger, &crate::spread::Active::all(), &mut None);
    let on_s: Vec<(Species, FaceLayer)> = flora.stands.iter().filter(|st| st.site == s).map(|st| (st.species, st.place)).collect();
    assert_eq!(on_s, vec![(TALL, FaceLayer::Plant), (LOW, FaceLayer::Under)], "the tall plant holds the face");
    flora.refresh_crowns(Some(&world));
    assert_eq!(flora.crowns_rebuild_diff(&world), None, "fresh crowns");

    let area = world.config().voxel_m * world.config().voxel_m;
    for z in 0..4u32 {
        for x in 0..8i64 {
            world.apply(WorldCommand::AddWater { x, y: 3, z, volume_m3: 1.0 * area });
        }
    }
    let mut drowned_in_a_slice = false;
    for _ in 0..16 {
        world.step();
        let before = flora.stands.iter().filter(|st| st.species == TALL).count();
        let Some(mut step) = flora.begin_planned_clocked(&world, 1) else { continue };
        let after = flora.stands.iter().filter(|st| st.species == TALL).count();
        if flora.spread_edits.is_some() && after < before {
            drowned_in_a_slice = true;
            let on_s: Vec<(Species, FaceLayer)> = flora.stands.iter().filter(|st| st.site == s).map(|st| (st.species, st.place)).collect();
            assert_eq!(on_s, vec![(LOW, FaceLayer::Plant)], "the plant beneath rose to the face");
            assert_eq!(flora.crowns_rebuild_diff(&world), None, "the crowns the step's reads see, after the drowning");
        }
        flora.read_planned(&mut step, &world, 1);
        flora.plan_drink(&mut step, &world, 1);
        flora.finish_planned(step, &world, 1);
        flora.settle_drink(&mut world);
        assert_eq!(flora.crowns_rebuild_diff(&world), None, "the crowns at the step's end");
        if drowned_in_a_slice {
            break;
        }
    }
    assert!(drowned_in_a_slice, "the tall plant drowned in a slice step's prep");
}
