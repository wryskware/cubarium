use super::super::patch_follow_grid_indep_tests::same_as_fresh;
use super::super::{ENV_MASK, Flavour, LiveGrid, POOL_BIT};
use crate::senses::{ENV_FOLIAGE, ENV_STRIPPED, ENV_TRUNK};
use crate::{Fauna, FaunaConfig};
use cubarium_voxel::{Command as Terrain, Material, Topology, WaterBackend, World, fixture};
use cubarium_voxel_flora::{
    Command, Deposit, DepositKind, FaceLayer, Flora, FloraConfig, FloraView, Profile, Site, Species,
    SpeciesConfig, snapshot,
};

const W: u32 = 16;
const D: u32 = 12;
const Y: u32 = 1;
const V: f64 = 0.125;

fn site(x: u32, z: u32) -> Site {
    Site { x, y: Y, z }
}

fn scene(slices: u32, seed: u64) -> (World, FloraConfig) {
    let world = fixture::shaped(
        cubarium_voxel::Config {
            seed,
            voxel_m: V,
            water_backend: WaterBackend::Cpu,
            ..fixture::config(W, 10, D, Topology::Torus)
        },
        |_, y, _| if y == Y { Material::Soil } else { Material::Air },
    );
    // Each of the three stocks is one voxel of volume per unit in this fixture.
    let config = FloraConfig {
        step_every: slices,
        plant_slices: slices,
        plant_slice_tile: 0,
        litter_kg_per_unit: V * V * V,
        dead_wood_kg_per_unit: V * V * V,
        carrion_kg_per_unit: V * V * V,
        litter_bulk_density_kg_m3: 1.0,
        dead_wood_bulk_density_kg_m3: 1.0,
        carrion_bulk_density_kg_m3: 1.0,
        decomposition: 0.0,
        wood_decomposition: 0.0,
        carrion_decomposition: 0.0,
        ..FloraConfig::for_voxel_size(V)
    };
    (world, config)
}

fn read(grid: &mut LiveGrid, world: &World, flora: &Flora, label: &str) {
    let mut config = FaunaConfig::default();
    config.maps.plant_clock = true;
    let fauna = Fauna::new(config);
    let (view, plants, animals) = (world.view(), flora.view(), fauna.view());
    let mut fresh = LiveGrid::default();
    fresh.refresh(&view, &plants, &animals, 1, (false, false));
    grid.refresh(&view, &plants, &animals, 1, (false, false));
    same_as_fresh(label, grid, &fresh);
}

fn put(flora: &mut Flora, at: Site, kind: DepositKind, organic: f64) {
    assert!(flora.deposit(at, Deposit { kind, organic, mineral: 0.0, energy: 0.0 }));
}

fn seed(flora: &mut Flora, world: &World, site: Site, species: Species, wood: f64) {
    assert!(flora.apply(world, Command::SeedOnFace { site, species, wood }));
}

fn cell(grid: &LiveGrid, world: &World, at: Site, row: u32) -> u8 {
    let view = world.view();
    grid.view(&view, Flavour::Flat).byte(world.config().index(at.x.into(), row, at.z))
}

fn pile(grid: &LiveGrid, at: Site) -> &[(u32, u32, f64)] {
    grid.pools.column((at.z * W + at.x) as usize)
}

#[test]
fn mixed_piles_cross_a_whole_cell_twice_in_one_tick() {
    for (seed, read_between) in [(11, false), (29, true)] {
        let (mut world, config) = scene(2, seed);
        let mut flora = Flora::new(config);
        let at = site(0, 0);
        flora.expose(&[site(1, 1)]);
        flora.step_clocked(&mut world, 1);
        let mut grid = LiveGrid::default();
        read(&mut grid, &world, &flora, "initial");
        let start = flora.view().touch_cursor();
        let address = flora.view().ground.as_ptr();
        put(&mut flora, at, DepositKind::Litter, 0.75);
        assert_eq!(flora.view().ground.as_ptr(), address, "arrival exercises the listed path");
        assert!(flora.view().touched_since(start).unwrap().sight_ground.is_empty());
        read(&mut grid, &world, &flora, "sub-voxel arrival");
        assert!(grid.ground_by_list);
        assert!(pile(&grid, at).is_empty());

        put(&mut flora, at, DepositKind::Carrion, 0.5);
        if read_between {
            read(&mut grid, &world, &flora, "mixed-stock intermediate");
            assert!(grid.ground_by_list);
            assert_eq!(pile(&grid, at), &[(Y + 1, Y + 2, f64::from(Y + 2) * V)]);
            assert_ne!(cell(&grid, &world, at, Y + 1) & POOL_BIT, 0);
        }
        assert!(flora.take_carrion(at, 0.5).is_some());
        read(&mut grid, &world, &flora, "back below one");
        assert!(grid.ground_by_list);
        assert!(pile(&grid, at).is_empty());
        assert_eq!(cell(&grid, &world, at, Y + 1) & POOL_BIT, 0);

        put(&mut flora, at, DepositKind::Carrion, 0.5);
        read(&mut grid, &world, &flora, "one voxel again");
        let held = flora.view().touch_cursor();
        let relaid = grid.relaid;
        assert!(flora.take_litter(at, 0.125).is_some());
        put(&mut flora, at, DepositKind::DeadWood, 0.125);
        assert!(flora.view().touched_since(held).unwrap().sight_ground.is_empty());
        read(&mut grid, &world, &flora, "one voxel after stock exchange");
        assert!(grid.ground_by_list);
        assert_eq!(grid.relaid, relaid);
    }
}

#[test]
fn overlapping_runs_survive_a_pile_moving_faces_and_excavation() {
    let (mut world, config) = scene(2, 41);
    let low = site(W - 1, 0);
    let high = Site { y: Y + 2, ..low };
    let destination = site(0, 0);
    world.apply(Terrain::SetMaterial { x: low.x.into(), y: high.y, z: low.z, material: Material::Rock });
    let mut flora = Flora::new(config);
    put(&mut flora, low, DepositKind::Litter, 5.0);
    put(&mut flora, high, DepositKind::Carrion, 2.0);
    flora.step_clocked(&mut world, 1);
    let mut grid = LiveGrid::default();
    read(&mut grid, &world, &flora, "two overlapping runs");
    assert_eq!(pile(&grid, low).len(), 2);
    // The ground's carcass tag is gone (a dead body is a remains record now): the same pile
    // leaves one face and arrives on another through a take and a deposit.
    assert!(flora.take_carrion(high, f64::MAX).is_some());
    put(&mut flora, destination, DepositKind::Carrion, 2.0);
    read(&mut grid, &world, &flora, "move to a new face across the seam");
    assert!(grid.ground_by_list);
    assert_eq!(pile(&grid, low).len(), 1);
    assert_eq!(pile(&grid, destination), &[(Y + 1, Y + 3, f64::from(Y + 3) * V)]);
    let parcel = flora.excavate(low);
    assert_eq!(parcel.litter.organic, 5.0);
    world.apply(Terrain::SetMaterial { x: low.x.into(), y: low.y, z: low.z, material: Material::Air });
    read(&mut grid, &world, &flora, "remove the piled support");
    assert!(grid.ground_by_list);
    assert!(pile(&grid, low).is_empty());
}

#[test]
fn terrain_prune_reindexes_at_the_read_between_plant_phases() {
    for slices in [1, 2] {
        let (mut world, config) = scene(slices, 73);
        let mut flora = Flora::new(config);
        let at = site(W - 1, D - 1);
        put(&mut flora, at, DepositKind::Litter, 2.0);
        flora.step_clocked(&mut world, 1);
        let mut grid = LiveGrid::default();
        read(&mut grid, &world, &flora, "before terrain prune");
        assert_eq!(pile(&grid, at).len(), 1);
        let held = flora.view().touch_cursor();
        world.advance_tick();
        world.apply(Terrain::SetMaterial { x: at.x.into(), y: at.y, z: at.z, material: Material::Air });
        let mut step = flora.begin_planned_clocked(&world, 1).expect("the slice is due");
        assert!(flora.view().ground_at(at).is_none());
        if slices == 2 {
            assert!(flora.view().touched_since(held).unwrap().ground_all);
        } else {
            assert!(flora.view().touched_since(held).is_none());
        }
        read(&mut grid, &world, &flora, "between prep and finish");
        assert!(!grid.ground_by_list);
        assert!(pile(&grid, at).is_empty());
        flora.read_planned(&mut step, &world, 1);
        flora.plan_drink(&mut step, &world, 1);
        if let Some(mut plan) = flora.take_drink_plan() {
            plan.withdraw(&mut world);
            flora.finish_drink(plan);
        }
        flora.finish_planned(step, &world, 1);
        read(&mut grid, &world, &flora, "after finish");
    }
}

#[test]
fn reload_or_clone_before_the_reader_sees_a_crossing() {
    let (mut world, config) = scene(2, 83);
    let mut flora = Flora::new(config);
    let at = site(0, D - 1);
    put(&mut flora, at, DepositKind::Litter, 0.875);
    flora.step_clocked(&mut world, 1);
    for load in [false, true] {
        let mut branch = flora.clone();
        let mut grid = LiveGrid::default();
        read(&mut grid, &world, &branch, "held sub-voxel grid");
        assert!(pile(&grid, at).is_empty());
        put(&mut branch, at, DepositKind::Litter, 0.25);
        branch = if load {
            snapshot::decode_in_world(&snapshot::encode(&branch), &world).unwrap()
        } else {
            branch.clone()
        };
        read(&mut grid, &world, &branch, "first read of the crossing after copy or load");
        assert!(!grid.ground_by_list);
        assert_eq!(pile(&grid, at).len(), 1);
        assert!(branch.take_litter(at, 0.25).is_some());
        read(&mut grid, &world, &branch, "the first downward push after copy or load");
        assert!(grid.ground_by_list);
        assert!(pile(&grid, at).is_empty());
    }
}

fn cap_config(c: &mut FloraConfig) {
    let sc = c.species_mut(Species::Glowcap);
    sc.alive_min = 0.01;
    sc.wood_max = 1.0;
    sc.alpha = 0.5;
    sc.reserve_cap = 2.0;
    sc.foliage_rate = 40.0;
    sc.reflush_below = 1.0;
    sc.graze_refuge = 0.0;
    sc.mycelium_graze_fraction = 1.0;
    sc.defence_per_bite = 0.0;
    sc.crown_height_m = [V, 4.0 * V];
    sc.crown_radius_m = [0.25 * V, 1.25 * V];
    sc.substrate_required = false;
    sc.cap_flush_wet = 0.0;
    sc.sun_cap_loss_per_s = 0.0;
    sc.sun_mycelium_loss_per_s = 0.0;
    sc.maintenance = 0.0;
    sc.senescence = 0.0;
    sc.propagule_rate = 0.0;
    let leaf = SpeciesConfig::foliage_layer([0.5, 1.0], 1.0, 1.0, 0.3);
    sc.profile = vec![
        Profile { wood_fraction_max: 0.5, height_m_max: None, layers: vec![leaf] },
        Profile {
            wood_fraction_max: 1.0,
            height_m_max: None,
            layers: vec![SpeciesConfig::trunk_layer([0.0, 0.5], 0.25, 0.3), leaf],
        },
    ];
}

#[test]
fn out_of_slice_bites_push_class_radius_rows_and_disc_count() {
    let (mut world, mut config) = scene(2, 101);
    cap_config(&mut config);
    let mut flora = Flora::new(config);
    let at = site(0, 0);
    seed(&mut flora, &world, at, Species::Glowcap, 1.0);
    flora.step_clocked(&mut world, 1);
    world.advance_tick(); // slice one is due, while this fungus is in slice zero
    let mut grid = LiveGrid::default();
    read(&mut grid, &world, &flora, "full adult");
    assert_eq!(grid.stands[0].discs.len(), 2);
    assert_eq!(cell(&grid, &world, at, Y + 1) & ENV_MASK, ENV_TRUNK);
    for across in [site(W - 1, 0), site(0, D - 1)] {
        assert_eq!(cell(&grid, &world, across, Y + 4) & ENV_MASK, ENV_FOLIAGE);
    }

    assert!(flora.take_foliage_of(at, FaceLayer::Fungus, f64::MAX, &(0..=9)).is_some());
    read(&mut grid, &world, &flora, "stripped cap");
    assert_eq!(cell(&grid, &world, at, Y + 4) & ENV_MASK, ENV_STRIPPED);
    assert!(flora.take_mycelium(at, 0.375).is_some());
    read(&mut grid, &world, &flora, "adult shrunk to radius 0.875 and row three");
    assert_eq!(grid.stands[0].discs.len(), 2);
    assert_eq!(cell(&grid, &world, at, Y + 3) & ENV_MASK, ENV_STRIPPED);
    assert_eq!(cell(&grid, &world, at, Y + 4) & ENV_MASK, 0);
    for across in [site(W - 1, 0), site(0, D - 1)] {
        assert_eq!(cell(&grid, &world, across, Y + 3) & ENV_MASK, 0);
    }
    assert!(flora.take_mycelium(at, 0.375).is_some());
    read(&mut grid, &world, &flora, "juvenile without a trunk");
    assert_eq!(grid.stands[0].discs.len(), 1);
    assert_eq!(cell(&grid, &world, at, Y + 1) & ENV_MASK, 0);
    assert_eq!(cell(&grid, &world, at, Y + 2) & ENV_MASK, ENV_STRIPPED);
    assert_eq!(grid.rebuilds, 1, "all three edits were patched");
}

#[test]
fn reflush_restores_the_original_footprint_with_or_without_an_intermediate_read() {
    for read_between in [false, true] {
        let (mut world, mut config) = scene(2, 107);
        cap_config(&mut config);
        let mut flora = Flora::new(config);
        let at = site(0, 0);
        seed(&mut flora, &world, at, Species::Glowcap, 1.0);
        let mut grid = LiveGrid::default();
        read(&mut grid, &world, &flora, "original footprint");
        assert_eq!(cell(&grid, &world, at, Y + 4) & ENV_MASK, ENV_FOLIAGE);
        assert!(flora.take_foliage_of(at, FaceLayer::Fungus, f64::MAX, &(0..=9)).is_some());
        if read_between {
            read(&mut grid, &world, &flora, "intermediate stripped footprint");
            assert_eq!(cell(&grid, &world, at, Y + 4) & ENV_MASK, ENV_STRIPPED);
        }
        flora.step_clocked(&mut world, 1);
        read(&mut grid, &world, &flora, "reflushed in the same world tick");
        assert_eq!(cell(&grid, &world, at, Y + 4) & ENV_MASK, ENV_FOLIAGE);
        assert_eq!(grid.rebuilds, 1);
    }
}

#[test]
fn an_editor_move_across_slices_and_same_slot_replant_clear_old_cells() {
    let (world, mut config) = scene(2, 113);
    let sc = config.species_mut(Species::Springturf);
    sc.crown_radius_m = [1.25 * V; 2];
    sc.crown_height_m = [V; 2];
    sc.profile = SpeciesConfig::one_stage(vec![SpeciesConfig::mat_layer([0.0, 1.0], 1.0, 1.0, 0.3)]);
    config.groundcover_field = false;
    let mut flora = Flora::new(config);
    let (from, to) = (site(0, 0), site(W / 2, D / 2));
    let wood = flora.config().species(Species::Springturf).wood_max;
    seed(&mut flora, &world, from, Species::Springturf, wood);
    let id = flora.view().stands[0].id;
    let mut grid = LiveGrid::default();
    read(&mut grid, &world, &flora, "original stand");
    flora.move_stand(&world, id, to).expect("transplant to an empty support");
    assert_eq!(flora.view().stands[0].id, id);
    read(&mut grid, &world, &flora, "same id, next slice");
    assert_eq!(cell(&grid, &world, from, Y + 1) & ENV_MASK, 0);
    assert_ne!(cell(&grid, &world, to, Y + 1) & ENV_MASK, 0);
    flora.remove_stand(&world, id).unwrap();
    let replacement = flora.config().species(Species::Velvetpad).wood_max;
    seed(&mut flora, &world, to, Species::Velvetpad, replacement);
    assert_ne!(flora.view().stands[0].id, id);
    read(&mut grid, &world, &flora, "new id and species in the same slot");
}

fn read_flooded_cover(reload: bool) {
    let (mut world, mut config) = scene(2, 127);
    config.groundcover_field = true;
    config.groundcover_drown_per_s = 1000.0;
    let sc = config.species_mut(Species::Springturf);
    sc.drown_depth_m = 0.25 * V;
    sc.crown_radius_m = [1.25 * V; 2];
    sc.crown_height_m = [V; 2];
    sc.profile = SpeciesConfig::one_stage(vec![SpeciesConfig::mat_layer([0.0, 1.0], 1.0, 1.0, 0.3)]);
    let wood = sc.wood_max;
    let mut flora = Flora::new(config);
    let at = site(0, 0);
    seed(&mut flora, &world, at, Species::Springturf, wood);
    seed(&mut flora, &world, site(W - 3, 4), Species::Springturf, wood);
    let mut grid = LiveGrid::default();
    read(&mut grid, &world, &flora, "before flooding");
    for across in [site(W - 1, 0), site(0, D - 1)] {
        assert_ne!(cell(&grid, &world, across, Y + 1) & ENV_MASK, 0);
    }
    world.apply(Terrain::AddWater { x: 0, y: Y + 1, z: 0, volume_m3: V * V * V });
    let _step = flora.begin_planned_clocked(&world, 1).expect("the flooded slice is due");
    assert!(flora.view().field.cell_at(at).is_none(), "the flooded cover has died");
    assert!(!flora.view().field.is_empty(), "the other slice still has cover");
    if reload {
        flora = snapshot::decode_in_world(&snapshot::encode(&flora), &world).unwrap();
    }
    read(&mut grid, &world, &flora, "fauna reads after drowning and before finish");
    for across in [site(W - 1, 0), site(0, D - 1)] {
        assert_eq!(cell(&grid, &world, across, Y + 1) & ENV_MASK, 0);
    }
}

#[test]
fn flooded_field_cover_is_gone_at_the_animals_prep_read() {
    read_flooded_cover(false);
}

#[test]
fn loading_between_field_drowning_and_showing_publish_recovers_the_current_cells() {
    read_flooded_cover(true);
}

#[test]
fn extreme_stock_and_invalid_densities_never_put_nonfinite_tops_in_the_grid() {
    let (world, config) = scene(2, 131);
    let at = site(1, 1);
    let mut flora = Flora::new(config.clone());
    put(&mut flora, at, DepositKind::Litter, f64::MAX);
    let fauna = Fauna::new(FaunaConfig::default());
    for density in [1.0, 0.0, f64::NAN] {
        let config = FloraConfig { litter_bulk_density_kg_m3: density, ..config.clone() };
        let view = FloraView { config: &config, ..flora.view() };
        let mut grid = LiveGrid::default();
        grid.refresh(&world.view(), &view, &fauna.view(), 1, (false, false));
        assert!(pile(&grid, at).iter().all(|&(from, to, top)| from < to && to <= world.config().height && top.is_finite()));
        if density == 1.0 {
            assert_eq!(pile(&grid, at)[0].1, world.config().height);
        }
    }
}

#[test]
fn a_geometry_only_config_replacement_invalidates_the_held_stand_discs() {
    let (world, mut config) = scene(2, 137);
    config.groundcover_field = false;
    let species = Species::Springturf;
    let sc = config.species_mut(species);
    sc.crown_height_m = [V; 2];
    sc.crown_radius_m = [0.5 * V; 2];
    sc.profile = SpeciesConfig::one_stage(vec![SpeciesConfig::mat_layer([0.0, 1.0], 1.0, 1.0, 0.3)]);
    let wood = sc.wood_max;
    let mut flora = Flora::new(config.clone());
    seed(&mut flora, &world, site(0, 0), species, wood);
    let mut grid = LiveGrid::default();
    read(&mut grid, &world, &flora, "narrow crown");
    let across = site(W - 1, 0);
    assert_eq!(cell(&grid, &world, across, Y + 1) & ENV_MASK, 0);
    let held = flora.view().touch_cursor();
    config.species_mut(species).crown_radius_m = [1.25 * V; 2];
    flora.replace_config(config).expect("valid crown dimensions");
    assert!(flora.view().touched_since(held).is_none());
    read(&mut grid, &world, &flora, "wider crown on identical stocks");
    assert_eq!(cell(&grid, &world, across, Y + 1) & ENV_MASK, ENV_FOLIAGE);
}

#[test]
fn drought_pushes_a_stripped_stand_and_its_shed_litter_on_its_own_slice() {
    let (mut world, mut config) = scene(2, 139);
    config.groundcover_field = false;
    let species = Species::Springturf;
    let sc = config.species_mut(species);
    sc.crown_height_m = [V; 2];
    sc.crown_radius_m = [1.25 * V; 2];
    sc.profile = SpeciesConfig::one_stage(vec![SpeciesConfig::mat_layer([0.0, 1.0], 1.0, 1.0, 0.3)]);
    sc.cure_after_s = 0.001;
    sc.cure_water = 0.25;
    sc.cure_resume_water = 0.5;
    sc.cure_shed = 1.0;
    sc.cure_max_s = 0.0;
    sc.maintenance = 0.0;
    sc.propagule_rate = 0.0;
    let wood = sc.wood_max;
    let foliage = wood * sc.alpha;
    config.litter_kg_per_unit *= 16.0 / foliage;
    let mut flora = Flora::new(config);
    let at = site(W - 1, D - 1);
    seed(&mut flora, &world, at, species, wood);
    let mut grid = LiveGrid::default();
    read(&mut grid, &world, &flora, "green stand");
    assert_eq!(cell(&grid, &world, at, Y + 1) & ENV_MASK, ENV_FOLIAGE);

    flora.step_clocked(&mut world, 1);
    read(&mut grid, &world, &flora, "inactive slice");
    assert!(!flora.view().stands[0].cured);
    assert!(pile(&grid, at).is_empty());

    world.advance_tick();
    flora.step_clocked(&mut world, 1);
    read(&mut grid, &world, &flora, "drought on the stand's own slice");
    assert!(flora.view().stands[0].cured);
    assert_eq!(cell(&grid, &world, at, Y + 1) & ENV_MASK, ENV_STRIPPED);
    assert!(!pile(&grid, at).is_empty());
    assert!(grid.ground_by_list);
}

#[test]
fn first_pile_allocation_uses_its_push_without_reindexing() {
    let (mut world, config) = scene(2, 149);
    let mut flora = Flora::new(config);
    flora.step_clocked(&mut world, 1);
    let mut grid = LiveGrid::default();
    read(&mut grid, &world, &flora, "empty ground index");
    let before = flora.view();
    let (cursor, address) = (before.touch_cursor(), before.ground.as_ptr());
    let at = site(2, 2);
    put(&mut flora, at, DepositKind::Litter, 2.0);
    let after = flora.view();
    assert_ne!(after.ground.as_ptr(), address, "first allocation");
    let changes = after.touched_since(cursor).unwrap();
    assert!(!changes.ground_all);
    assert_eq!(changes.sight_ground, &[at]);
    read(&mut grid, &world, &flora, "after first allocation");
    assert_eq!(pile(&grid, at).len(), 1);
    assert!(grid.ground_by_list, "a named arrival does not require a full reindex");
}
