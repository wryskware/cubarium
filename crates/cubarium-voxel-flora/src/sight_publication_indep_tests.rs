use crate::{Deposit, DepositKind, Flora, FloraConfig, Site, snapshot};
use cubarium_voxel::{Topology, World, fixture};

const SITE: Site = Site { x: 1, y: 1, z: 1 };

fn fixture() -> (World, Flora) {
    let world = fixture::flat(fixture::config(8, 8, 4, Topology::Torus), SITE.y);
    let v = world.config().voxel_m;
    let flora = Flora::new(FloraConfig {
        voxel_m: v,
        step_every: 2,
        plant_slices: 2,
        plant_slice_tile: 0,
        litter_kg_per_unit: v * v * v,
        litter_bulk_density_kg_m3: 1.0,
        decomposition: 5.0,
        ..FloraConfig::for_voxel_size(v)
    });
    (world, flora)
}

fn add(flora: &mut Flora, organic: f64) {
    assert!(flora.deposit(SITE, Deposit { kind: DepositKind::Litter, organic, mineral: 0.0, energy: 0.0 }));
}

#[test]
fn restart_between_plant_phases_reseeds_the_pile_baseline_after_decay() {
    let (world, mut flora) = fixture();
    flora.refresh_crowns(Some(&world));
    add(&mut flora, 1.125);
    let mut step = flora.begin_planned_clocked(&world, 1).expect("slice zero starts");
    let old = flora.touched().cursor();
    // Put the same restart between phases that an exhausted publication log would cause.
    flora.crowns.touched.restart();
    assert!(flora.touched().since(old).is_none());
    let held = flora.touched().cursor();
    flora.read_planned(&mut step, &world, 1);
    flora.plan_drink(&mut step, &world, 1);
    flora.take_drink_plan().expect("the planned phase completed");
    flora.finish_planned(step, &world, 1);
    assert!(flora.view().ground_at(SITE).unwrap().litter < 1.0);
    assert!(flora.touched().since(held).unwrap().sight_ground.contains(&SITE));
    assert!(flora.touched().piles_known());
    let held = flora.touched().cursor();
    add(&mut flora, 0.125);
    assert!(flora.touched().since(held).unwrap().sight_ground.is_empty());
    add(&mut flora, 0.25);
    assert_eq!(flora.touched().since(held).unwrap().sight_ground, &[SITE]);
}

#[test]
fn the_first_plant_step_after_copy_or_load_uses_the_new_pile_baseline() {
    let (world, mut original) = fixture();
    add(&mut original, 1.5);
    let previous = original.touched().cursor();
    let bytes = snapshot::encode(&original);
    for mut flora in [original.clone(), snapshot::decode_in_world(&bytes, &world).unwrap()] {
        assert!(flora.touched().since(previous).is_none());
        flora.step_planned_clocked(&world, 1);
        flora.take_drink_plan().unwrap();
        assert!(flora.touched().piles_known());
        assert!(flora.view().ground_at(SITE).unwrap().litter > 1.0);
        let held = flora.touched().cursor();
        add(&mut flora, 0.125);
        assert!(flora.touched().since(held).unwrap().sight_ground.is_empty());
        assert!(flora.take_litter(SITE, 0.75).is_some());
        assert_eq!(flora.touched().since(held).unwrap().sight_ground, &[SITE]);
    }
}

#[test]
fn a_promoted_plant_with_the_old_occupants_stocks_still_pushes_its_crown() {
    use crate::{Command, FaceLayer, Species, SpeciesConfig};
    use cubarium_voxel::{Command as Terrain, Material};

    let (mut world, base) = fixture();
    world.apply(Terrain::SetMaterial { x: SITE.x.into(), y: SITE.y, z: SITE.z, material: Material::Soil });
    let mut config = base.config().clone();
    let v = config.voxel_m;
    config.groundcover_field = false;
    for (species, height, tolerance, radius) in [
        (Species::Springturf, 4.0, 0.25, 1.25),
        (Species::Velvetpad, 1.0, 2.0, 0.5),
    ] {
        let sc = config.species_mut(species);
        sc.wood_max = 1.0;
        sc.alpha = 1.0;
        sc.maintenance = 0.0;
        sc.senescence = 0.0;
        sc.propagule_rate = 0.0;
        sc.cure_after_s = 0.0;
        sc.crown_height_m = [height * v; 2];
        sc.crown_radius_m = [radius * v; 2];
        sc.drown_depth_m = tolerance * v;
        sc.profile = SpeciesConfig::one_stage(vec![SpeciesConfig::mat_layer([0.0, 1.0], 1.0, 1.0, 0.3)]);
    }
    let mut flora = Flora::new(config);
    assert!(flora.apply(&world, Command::SeedOnFace { site: SITE, species: Species::Springturf, wood: 1.0 }));
    assert!(flora.apply(&world, Command::SeedBeneath { site: SITE, species: Species::Velvetpad, wood: 1.0 }));
    flora.step_clocked(&mut world, 1);
    let before = flora.view();
    let top = before.stand_at(SITE).unwrap();
    let under = before.stand_in(SITE, FaceLayer::Under).unwrap();
    assert_eq!(top.species, Species::Springturf);
    assert_eq!(under.species, Species::Velvetpad);
    assert_eq!((top.wood, top.layer_stock), (under.wood, under.layer_stock));
    let held = before.touch_cursor();

    world.advance_tick();
    world.advance_tick();
    world.apply(Terrain::AddWater { x: SITE.x.into(), y: SITE.y + 1, z: SITE.z, volume_m3: v * v * v });
    let _step = flora.begin_planned_clocked(&world, 1).unwrap();
    let after = flora.view();
    let survivor = after.stand_at(SITE).unwrap();
    assert_eq!((survivor.species, survivor.place), (Species::Velvetpad, FaceLayer::Plant));
    assert_eq!(after.stands.len(), 1);
    let changes = after.touched_since(held).unwrap();
    let splice = changes.sight_splices.as_ref().unwrap();
    assert!(
        splice.map(1).is_none() || changes.sight_stands.contains(&0),
        "the reader must reread the promoted survivor at its new face layer"
    );
}
