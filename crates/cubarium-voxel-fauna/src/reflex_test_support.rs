//! Small authored fixtures shared only by the independent reflex tests.
use crate::{Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::{Command as Edit, Config, Material, Topology, World};
use cubarium_voxel_flora::{Face, FaceDir, Flora, FloraConfig, Site, VineSeed};

pub(crate) const V: f64 = 0.25;

pub(crate) fn flat(topology: Topology) -> World {
    let mut world = World::empty(Config {
        width: 25,
        height: 12,
        depth: 25,
        voxel_m: V,
        topology,
        soil_hold_deg: 0.0,
        ..Config::default()
    });
    for x in 0..25 {
        for z in 0..25 {
            for y in 1..=2 {
                world.apply(Edit::SetMaterial {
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

pub(crate) fn plants() -> Flora {
    let mut c = FloraConfig::default();
    c.voxel_m = V;
    c.film_land_moisture_min = 0.0;
    c.film_land_growth_per_s = 1.0;
    c.film_seed_per_m2 = 0.4;
    c.film_capacity_per_m2 = 1.0;
    c.film_land_capacity_per_m2 = 1.0;
    c.film_land_capacity_wet_per_m2 = 1.0;
    c.film_graze_refuge = 0.25;
    c.film_maintenance_per_s = 0.0;
    c.film_spread_per_s = 0.0;
    c.latticevine.faces_per_bloom = 4.0;
    c.latticevine.bloom_span_m = 2.0;
    c.latticevine.flower_s = 0.01;
    c.latticevine.fruit_s = 100.0;
    Flora::new(c)
}

/// The public founder command seeds submerged film. Drain it onto land without
/// advancing the world, preserving its real stock, refuge and grazing bookkeeping.
pub(crate) fn seed_land_film(world: &mut World, flora: &mut Flora) {
    let mut sites = Vec::new();
    for x in 0..world.config().width {
        for z in 0..world.config().depth {
            if let Some(y) = world.view().highest_support_in(i64::from(x), z, 0, 10) {
                sites.push(Site { x, y, z });
            }
        }
    }
    let volume_m3 = world.config().voxel_volume();
    for s in &sites {
        world.apply(Edit::AddWater {
            x: i64::from(s.x),
            y: s.y + 1,
            z: s.z,
            volume_m3,
        });
    }
    assert!(flora.seed_film(world) > 0);
    for s in &sites {
        world.apply(Edit::RemoveWater {
            x: i64::from(s.x),
            y: s.y + 1,
            z: s.z,
            volume_m3,
        });
    }
}

pub(crate) fn snail(world: &World, x: i64, z: u32) -> Fauna {
    let mut c = FaunaConfig::default();
    let p = &mut c.founders[Founder::RippleSnail.index()];
    let am = p.amphibious.as_mut().unwrap();
    am.on_land = true;
    am.roam_search_m = 1.0;
    am.step_moisture_min = 0.0;
    p.water_margin_m = 0.0;
    let mut f = Fauna::new(c);
    assert!(f.apply(
        world,
        Command::IntroduceFounder {
            x,
            z,
            founder: Founder::RippleSnail,
            stores: StartingStores::FULL,
            heading_rad: 0.0,
        }
    ));
    let id = f.animals()[0].id;
    let mut a = f.body_mut(id);
    a.mobility.thirsty = false;
    a.mobility.retract_ticks = 0;
    a.mobility.mode = crate::MobilityMode::Ground;
    a.state = crate::State::Resting;
    a.eating = false;
    drop(a);
    f
}

pub(crate) fn pillar(world: &mut World, flora: &mut Flora, x: u32, z: u32) -> (Site, Vec<Face>) {
    for y in 3..=6 {
        world.apply(Edit::SetMaterial {
            x: i64::from(x),
            y,
            z,
            material: Material::Rock,
        });
    }
    let root = Site { x: x - 1, y: 2, z };
    let first = Face::new(x, 3, z, FaceDir::NegX);
    let id = flora
        .seed_vine(
            world,
            VineSeed {
                root,
                first,
                reserve: 10.0,
                lineage: None,
            },
        )
        .unwrap();
    let mut faces = vec![first];
    for y in 4..=6 {
        let face = Face::new(x, y, z, FaceDir::NegX);
        assert!(flora.cover_face(world, id, face, 1.0));
        faces.push(face);
    }
    (root, faces)
}

pub(crate) fn reload(world: &World, flora: &Flora) -> (World, Flora) {
    let w = cubarium_voxel::snapshot::decode(&cubarium_voxel::snapshot::encode(world)).unwrap();
    let f = cubarium_voxel_flora::snapshot::decode_in_world(
        &cubarium_voxel_flora::snapshot::encode(flora),
        &w,
    )
    .unwrap();
    (w, f)
}
