use cubarium_voxel::{Command as WorldCommand, Config, DT, Material, Topology, World};

use super::{Command, Flora, FloraConfig, Site, Species, SpeciesConfig};

const TREE: Species = Species::Bloomcrown;
const OTHER: Species = Species::Lanternberry;
const TURF: Species = Species::Springturf;
const RATE: f64 = 0.002;
const PULSE: f64 = RATE * DT;

fn plot(n: u32, d: u32, voxel_m: f64, topology: Topology, available: f64, closed: bool) -> World {
    let mut grid = Config {
        width: n,
        depth: d,
        height: 8,
        voxel_m,
        topology,
        seed: 703,
        closed_water_budget: closed,
        initial_atmosphere_m3: 0.0,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        soil_hold_deg: 0.0, ..Config::default()
    };
    grid.climate.cc_per_c = 0.0;
    let mut world = World::empty(grid);
    for x in 0..n {
        for z in 0..d {
            soil(&mut world, x, z, available);
        }
    }
    world
}

fn soil(world: &mut World, x: u32, z: u32, available: f64) {
    let m = &world.config().materials;
    let wilt = m.wilting_point(Material::Soil);
    let pore = wilt + available * (m.field_capacity(Material::Soil) - wilt);
    let volume_m3 = pore * m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    let x = i64::from(x);
    world.apply(WorldCommand::AddWater { x, y: 1, z, volume_m3 });
    world.apply(WorldCommand::SetMaterial { x, y: 1, z, material: Material::Soil });
}

fn config() -> FloraConfig {
    let mut fc = FloraConfig {
        groundcover_field: false,
        groundcover_founder_cover: 0.5,
        transpiration_vpd_ref: 0.5,
        transpiration_vpd_floor: 0.25,
        ..FloraConfig::default()
    };
    for species in [TREE, OTHER, TURF] {
        let sc = fc.species_mut(species);
        sc.transpiration_m_per_s = RATE;
        sc.wood_max = 1.0;
        sc.alpha = if species == TURF { 1.0 } else { 5.0 };
        sc.rooting_depth = 1;
        sc.rooting_radius = 0;
        sc.foliage_kg_per_unit = 0.25;
        sc.specific_leaf_area_m2_per_kg = 8.0;
        sc.wilt_water = 0.0;
        sc.full_water = 0.5;
        sc.dark_damp = 0.0;
        sc.cure_after_s = 0.0;
        sc.water_depth_min_m = 0.0;
        sc.assimilation = 0.0;
        sc.profile = SpeciesConfig::one_stage(vec![SpeciesConfig::foliage_layer(
            [0.0, 1.0], 1.0, 1.0, 0.5,
        )]);
        sc.crown_radius_m = [0.125; 2];
        sc.maintenance = 0.0;
        sc.senescence = 0.0;
        sc.foliage_rate = 0.0;
        sc.wood_rate = 0.0;
        sc.propagule_rate = 0.0;
    }
    fc
}

fn at(x: u32, z: u32) -> Site {
    Site { x, y: 1, z }
}

fn seed(flora: &mut Flora, world: &World, x: u32, z: u32, species: Species) {
    assert!(flora.apply(world, Command::Seed { x: x.into(), z, species, wood: 1.0 }));
}

fn plant(flora: &mut Flora, world: &World, x: u32, z: u32, species: Species, leaf_m2: f64) {
    seed(flora, world, x, z, species);
    let sc = flora.config.species(species);
    let stand = flora.stands.iter_mut().find(|s| s.site == at(x, z)).unwrap();
    // Each fixture foliage unit supplies 0.25 kg × 8 m²/kg = 2 m² of leaves.
    stand.foliage = leaf_m2 / 2.0;
    stand.bin_foliage(sc, world.config().voxel_m);
}

fn stand_receipt(flora: &Flora, x: u32, z: u32) -> f64 {
    flora.view().stand_at(at(x, z)).unwrap().water_m3
}

fn stock_receipt(flora: &Flora, x: u32, z: u32) -> f64 {
    flora.view().field.cell_at(at(x, z)).unwrap().stock(TURF).unwrap().water_m3
}

fn near(got: f64, want: f64, what: &str) {
    // Fewer than 32 soil terms, each below 1 m³. 128 f64 epsilons allow roundoff
    // from pore-to-volume conversion, summing soil, and subtracting two totals.
    let tolerance = 128.0 * f64::EPSILON;
    assert!((got - want).abs() <= tolerance, "{what}: got {got:.16e}, expected {want:.16e}");
}

#[test]
fn one_square_metre_closes_on_one_four_or_sixteen_columns() {
    for n in [1, 2, 4] {
        let mut world = plot(n, n, 1.0 / f64::from(n), Topology::Ring, 1.0, true);
        let mut flora = Flora::new(config());
        let area = 1.0 / f64::from(n * n);
        for x in 0..n {
            for z in 0..n {
                // Two square metres of leaf per square metre of ground.
                plant(&mut flora, &world, x, z, TURF, 2.0 * area);
            }
        }
        let soil_before = world.pore_m3();
        let air_before = world.atmosphere_m3();
        flora.step(&mut world);
        let mut receipts = 0.0;
        for stand in flora.view().stands {
            near(stand.water_m3, PULSE * area, "each column's receipt");
            receipts += stand.water_m3;
        }
        near(receipts, PULSE, "receipts across one square metre");
        near(soil_before - world.pore_m3(), PULSE, "one square metre of soil");
        near(world.view().ledger.transpiration_out, receipts, "world tally");
        near(flora.view().ledger.transpired_m3, receipts, "plant tally");
        near(world.atmosphere_m3() - air_before, receipts, "water delivered to air");
        near(world.view().total_residual(), 0.0, "closed-world residual");
    }
}

#[test]
fn three_overlapping_closed_stands_pay_once_for_the_same_square_metre() {
    let mut world = plot(4, 4, 0.25, Topology::Ring, 1.0, true);
    let mut fc = config();
    fc.bloomcrown.crown_radius_m = [2.0; 2];
    let mut flora = Flora::new(fc);
    for x in 0..3 {
        // Every crown covers all sixteen columns. Each has twice the leaf area for closure.
        plant(&mut flora, &world, x, 1, TREE, 2.0);
    }
    let before = world.pore_m3();
    flora.step(&mut world);
    for x in 0..3 {
        near(stand_receipt(&flora, x, 1), PULSE / 3.0, "one third of the same ground");
    }
    near(before - world.pore_m3(), PULSE, "closed ground pays once");
}

#[test]
fn small_canopies_pay_for_leaves_up_to_exact_closure() {
    for leaf_m2 in [0.0_f64, 1.0 / 128.0, 0.5, 1.0, 2.0] {
        let mut world = plot(1, 1, 1.0, Topology::Ring, 1.0, true);
        let mut flora = Flora::new(config());
        plant(&mut flora, &world, 0, 0, TREE, leaf_m2);
        let before = world.pore_m3();
        flora.step(&mut world);
        let want = leaf_m2.min(1.0) * PULSE;
        near(stand_receipt(&flora, 0, 0), want, "sub-column to closed receipt");
        near(before - world.pore_m3(), want, "sub-column to closed soil loss");
    }
}

#[test]
fn root_moisture_and_humid_air_multiply_the_covered_area() {
    for (available, humid, fraction) in [
        (1.0, false, 1.0),
        (0.25, false, 0.5),
        (1.0, true, 0.25),
        (0.25, true, 0.125),
    ] {
        let mut world = plot(1, 1, 1.0, Topology::Ring, available, true);
        if humid {
            // With temperature scaling off, adding this puts the air above saturation.
            let k = world.config().climate.capacity_share;
            let v = 1.1 * k * world.view().ledger.expected_total() / (1.0 - 1.1 * k);
            world.apply(WorldCommand::AddAtmosphere { volume_m3: v });
            assert!(world.rh() >= 1.0, "setup: humid air must reach the floor");
        }
        let mut flora = Flora::new(config());
        plant(&mut flora, &world, 0, 0, TREE, 0.5);
        let before = world.pore_m3();
        flora.step(&mut world);
        // 0.5 m², moisture 0.25/0.5 when dry, and air floor 1/4 when saturated.
        let want = 0.5 * PULSE * fraction;
        near(stand_receipt(&flora, 0, 0), want, "moisture × air × area receipt");
        near(before - world.pore_m3(), want, "moisture × air × area soil loss");
    }
}

#[test]
fn closed_crown_shares_with_turf_across_ring_and_torus_seams() {
    for (topology, tree_z, turf_z) in [(Topology::Ring, 1, 0), (Topology::Torus, 0, 3)] {
        let mut world = plot(4, 4, 1.0, topology, 1.0, true);
        let mut fc = config();
        fc.groundcover_field = true;
        // Radius 1.5 includes the four diagonals: these crowns each cover nine columns.
        fc.bloomcrown.crown_radius_m = [1.5; 2];
        fc.springturf.transpiration_m_per_s = RATE / 2.0;
        let mut flora = Flora::new(fc);
        plant(&mut flora, &world, 0, tree_z, TREE, 9.0);
        seed(&mut flora, &world, 3, turf_z, TURF);
        let before = world.pore_m3();
        flora.step(&mut world);
        // The only shared column is diagonally across the seam. The closed tree's
        // 1 m² and the turf stock's 0.5 m² split that m² 2:1. The turf's half-rate
        // then applies to its third, independently of the cover split.
        let tree = (8.0 + 2.0 / 3.0) * PULSE;
        let turf = PULSE / 6.0;
        near(stand_receipt(&flora, 0, tree_z), tree, "tree share");
        near(stock_receipt(&flora, 3, turf_z), turf, "half-rate turf share");
        near(before - world.pore_m3(), tree + turf, "joint loss under the crown");
    }
}

#[test]
fn zero_rate_and_cured_neighbours_do_not_reduce_the_green_share() {
    for field in [false, true] {
        for cured in [false, true] {
            let mut world = plot(3, 3, 1.0, Topology::Ring, 0.75, true);
            let mut fc = config();
            fc.groundcover_field = field;
            fc.bloomcrown.crown_radius_m = [1.5; 2];
            fc.springturf.cure_after_s = DT;
            fc.springturf.cure_resume_water = 0.9;
            if !cured {
                fc.springturf.transpiration_m_per_s = 0.0;
            }
            let mut flora = Flora::new(fc);
            plant(&mut flora, &world, 1, 1, TREE, 9.0);
            seed(&mut flora, &world, 0, 0, TURF);
            if field {
                flora.field.cells[0].stocks[0].cured = cured;
            } else {
                flora.stands.iter_mut().find(|s| s.species == TURF).unwrap().cured = cured;
            }
            let before = world.pore_m3();
            flora.step(&mut world);
            near(stand_receipt(&flora, 1, 1), 9.0 * PULSE, "green share with inactive neighbour");
            let turf = if field { stock_receipt(&flora, 0, 0) } else { stand_receipt(&flora, 0, 0) };
            assert_eq!(turf, 0.0, "inactive neighbour receipt, field={field} cured={cured}");
            near(before - world.pore_m3(), 9.0 * PULSE, "loss with inactive neighbour");
        }
    }
}

#[test]
fn cured_turf_leaves_drinkable_soil_untouched_then_wakes_in_wet_soil() {
    for field in [false, true] {
        let mut world = plot(1, 1, 1.0, Topology::Ring, 0.5, true);
        let mut fc = config();
        fc.groundcover_field = field;
        fc.springturf.cure_after_s = DT;
        fc.springturf.cure_water = 0.65;
        fc.springturf.cure_resume_water = 0.75;
        fc.springturf.cure_shed = 0.0;
        let mut flora = Flora::new(fc);
        seed(&mut flora, &world, 0, 0, TURF);
        let dormant = |f: &Flora| if field {
            f.view().field.cell_at(at(0, 0)).unwrap().stock(TURF).unwrap().cured
        } else {
            f.view().stand_at(at(0, 0)).unwrap().cured
        };
        flora.step(&mut world);
        assert!(dormant(&flora), "setup: turf cures below available water 0.65");
        let soil_before = world.pore_m3();
        let air_before = world.atmosphere_m3();
        for _ in 0..4 {
            flora.step(&mut world);
            assert!(dormant(&flora), "soil stays below the wake line");
            assert_eq!(world.pore_m3(), soil_before, "no soil draw while cured");
            assert_eq!(world.atmosphere_m3(), air_before, "no release while cured");
            let receipt = if field { stock_receipt(&flora, 0, 0) } else { stand_receipt(&flora, 0, 0) };
            assert_eq!(receipt, 0.0, "cured turf receives no water");
        }
        let mut wet = plot(1, 1, 1.0, Topology::Ring, 1.0, true);
        flora.step(&mut wet);
        assert!(!dormant(&flora), "soil above 0.75 wakes the turf");
        let before = wet.pore_m3();
        flora.step(&mut wet);
        near(before - wet.pore_m3(), if field { 0.5 * PULSE } else { PULSE }, "awake turf draws");
    }
}

#[test]
fn scarce_root_water_is_split_in_the_ratio_of_demand() {
    let mut world = plot(4, 1, 1.0, Topology::Ring, 0.0, true);
    // Replace one dry support with soil holding a known increment above wilting.
    let x = 1;
    world.apply(WorldCommand::SetMaterial { x, y: 1, z: 0, material: Material::Air });
    let stock = 1.0 / 8192.0;
    world.apply(WorldCommand::AddWater { x, y: 1, z: 0, volume_m3: stock });
    world.apply(WorldCommand::SetMaterial { x, y: 1, z: 0, material: Material::Soil });

    let mut fc = config();
    for species in [TREE, OTHER] {
        let sc = fc.species_mut(species);
        sc.rooting_radius = 1;
        // Make the soil term 1 for this positive root-box mean.
        sc.full_water = 1e-6;
        sc.transpiration_m_per_s = 1.0;
    }
    // The split in the ratio of demand is the rule before 2026-12-14, kept as the knobs' off
    // value; the bigger plant drinking first is `root_water_tests`'.
    (fc.roots_grow, fc.bigger_drinks_first) = (false, false);
    let mut flora = Flora::new(fc);
    plant(&mut flora, &world, 1, 0, TREE, 0.25);
    plant(&mut flora, &world, 2, 0, OTHER, 0.75);
    let before = world.pore_m3();
    let air_before = world.atmosphere_m3();
    flora.step(&mut world);
    // Both root boxes reach the one drinkable voxel. Their 0.25·DT and 0.75·DT
    // demands overbook it, so only the increment above wilting is split 1:3.
    near(stand_receipt(&flora, 1, 0), stock / 4.0, "first receipt on scarce water");
    near(stand_receipt(&flora, 2, 0), stock * 0.75, "second receipt on scarce water");
    near(before - world.pore_m3(), stock, "only the increment above wilting is drinkable");
    near(world.view().ledger.transpiration_out, stock, "scarce-water tally");
    near(world.atmosphere_m3() - air_before, stock, "scarce water reaches the air");
    let wilt = world.config().materials.wilting_point(Material::Soil);
    for x in 0..4 {
        near(world.view().pore_at(x, 1, 0), wilt, "each soil voxel stops at the wilting floor");
    }
}

#[test]
fn crossing_a_slice_boundary_preserves_each_crowns_share() {
    for (slices, tile) in [(1, 0), (2, 0), (2, 3)] {
        let mut world = plot(6, 3, 1.0, Topology::Ring, 1.0, false);
        world.set_water_every(100);
        let mut fc = config();
        fc.step_every = 2;
        fc.plant_slices = slices;
        fc.plant_slice_tile = tile;
        for species in [TREE, OTHER] {
            let sc = fc.species_mut(species);
            sc.crown_radius_m = [1.5; 2];
        }
        let mut flora = Flora::new(fc);
        plant(&mut flora, &world, 2, 1, TREE, 9.0);
        plant(&mut flora, &world, 3, 1, OTHER, 4.5);
        let (census, _) = flora.spread_census(&world);
        assert_eq!(census.len(), slices as usize);
        assert!(census.iter().all(|s| s.stands == 2 / slices as usize));

        // Start-up gives a partial span to the first slice. Sum only the next full period.
        for _ in 0..2 {
            world.step();
            flora.step_clocked(&mut world, 1);
        }
        let (areas, _) = flora.transpiring_ground_m2(world.config());
        // The 3x3 crowns share six columns in a 2:1 ratio and each has three exclusive
        // columns at its own cover. A gets 3+6·2/3, B gets 3/2+6·1/3 square metres.
        near(areas[0], 7.0, "whole-world first crown");
        near(areas[1], 3.5, "whole-world second crown");
        let before = world.view().ledger.transpiration_out;
        for _ in 0..2 {
            world.step();
            flora.step_clocked(&mut world, 1);
        }
        near(stand_receipt(&flora, 2, 1), 2.0 * PULSE * areas[0], "first crown receipt");
        near(stand_receipt(&flora, 3, 1), 2.0 * PULSE * areas[1], "second crown receipt");
        near(world.view().ledger.transpiration_out - before, 2.0 * PULSE * 10.5, "one full period");
    }
}

#[test]
fn a_vine_drinks_its_configured_volume_per_full_face() {
    use super::{Face, FaceDir, VineSeed};

    for (voxel_m, faces) in [(1.0, 1), (0.5, 3)] {
        for seep_drinker in [false, true] {
            let mut world = plot(4, 1, voxel_m, Topology::Ring, 1.0, true);
            for y in 2..=4 {
                world.apply(WorldCommand::SetMaterial { x: 2, y, z: 0, material: Material::Rock });
            }
            let mut fc = config();
            let vine = &mut fc.latticevine;
            vine.rooting_depth = 1;
            vine.rooting_radius = 0;
            vine.transpiration_m3_per_s = RATE;
            vine.wilt_water = 0.0;
            vine.full_water = 0.5;
            vine.seep_drinker = seep_drinker;
            vine.spread_cost = 1e12;
            vine.sister_cost = 1e12;
            vine.spur_reserve_min = 1e12;
            let mut flora = Flora::new(fc);
            let wall = |y| Face::new(2, y, 0, FaceDir::NegX);
            let id = flora.seed_vine(&world, VineSeed {
                root: at(1, 0), first: wall(2), reserve: 1.0, lineage: None,
            }).expect("wall face at the foot");
            for y in 3..=faces + 1 {
                assert!(flora.cover_face(&world, id, wall(y), 1.0));
            }
            let before = world.pore_m3();
            flora.step(&mut world);
            // The configured knob is m³/s per full face. One face draws RATE·DT,
            // three draw 3·RATE·DT even when those faces have smaller area.
            let want = f64::from(faces) * PULSE;
            near(flora.view().cover.vine(id).unwrap().drank_m3, want, "vine receipt");
            near(before - world.pore_m3(), want, "soil lost to vine");
            near(world.atmosphere_m3(), want, "vine water reached the air");
        }
    }
}
