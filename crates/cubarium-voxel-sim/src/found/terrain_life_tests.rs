//! MAP-SCULPT's check of [`life_on_cells`] (contract §9): a plant on a raised column is hit,
//! a plant under a raised overhang is not, and a body is hit through its headroom.
use super::*;
use crate::edit::{At, Edit};
use cubarium_voxel_fauna::{BodySpec, BodyStage, Group};
use crate::found::LayerConfig;
use cubarium_voxel::{CellEdit, Command, Config, Material};
use cubarium_voxel_fauna::{FaunaConfig, Founder};
use cubarium_voxel_flora::{FloraConfig, PlantStage, Species};

const V: f64 = 0.25;

/// A soil plain (support y = 2) with a thin rock overhang at `y 12..=13` over `x 10..=12, z 10..=12`.
fn world() -> World {
    let mut w = World::empty(Config { width: 48, height: 24, depth: 24, voxel_m: V, ..Config::default() });
    for z in 0..24 {
        for x in 0..48i64 {
            for y in 1..=2 {
                w.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
            }
            if (10..=12).contains(&x) && (10..=12).contains(&z) {
                for y in 12..=13 {
                    w.apply(Command::SetMaterial { x, y, z, material: Material::Rock });
                }
            }
        }
    }
    w
}

#[test]
fn a_raised_column_hits_its_plant_and_not_the_plant_under_a_raised_overhang() {
    let mut world = world();
    let layers = LayerConfig { flora: FloraConfig::for_voxel_size(V), fauna: FaunaConfig::default() };
    let (mut flora, mut fauna) = layers.layers();
    {
        let mut e = Edit::new(&world, &mut flora, &mut fauna);
        e.place_plant(Species::Bloomcrown, At::Column { x: 30, z: 6 }, PlantStage::Mature).unwrap();
        e.place_plant(Species::Bloomcrown, At::Face { x: 11, y: 2, z: 11 }, PlantStage::Seedling).unwrap();
        e.place_plant(Species::Bloomcrown, At::Column { x: 40, z: 18 }, PlantStage::Mature).unwrap();
        let adult = BodySpec { stage: BodyStage::Adult, fullness: Some(0.8), stomach: None, group: Group::Auto, heading_rad: 0.0, ..BodySpec::default() };
        e.place_animal(Founder::Browser, At::Column { x: 20, z: 18 }, adult).unwrap();
    }
    let stands: Vec<(u64, Site)> = flora.view().stands.iter().map(|s| (s.id, s.site)).collect();
    let id_at = |x: u32, z: u32| stands.iter().find(|(_, s)| (s.x, s.z) == (x, z)).unwrap().0;
    let (open, cave, far) = (id_at(30, 6), id_at(11, 11), id_at(40, 18));
    let body = fauna.view().animals[0].id;
    // Raise the open plant's column and the roof over the cave by one cell each; the body's
    // column gets a cell several rows above its support, inside its headroom.
    let (_, changed) = world.apply_batch_logged(&[
        CellEdit { x: 30, y: 3, z: 6, material: Material::Soil },
        CellEdit { x: 11, y: 14, z: 11, material: Material::Rock },
    ]);
    let hits = life_on_cells(&world, &flora, &fauna, &changed);
    assert!(hits.contains(&RuntimeRef::Stand(open)), "the raised column's plant: {hits:?}");
    assert!(!hits.contains(&RuntimeRef::Stand(cave)), "the cave's plant: its cells did not change");
    assert!(!hits.contains(&RuntimeRef::Stand(far)));
    assert!(!hits.iter().any(|h| matches!(h, RuntimeRef::Animal(_))));
    let (_, changed) = world.apply_batch_logged(&[CellEdit { x: 20, y: 4, z: 18, material: Material::Soil }]);
    let hits = life_on_cells(&world, &flora, &fauna, &changed);
    assert_eq!(hits, vec![RuntimeRef::Animal(body)], "a cell in the body's headroom hits it");
    assert!(life_on_cells(&world, &flora, &fauna, &[]).is_empty());
}
