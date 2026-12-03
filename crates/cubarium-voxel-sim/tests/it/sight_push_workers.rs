use cubarium_voxel::{Material, Topology, WaterBackend, fixture};
use cubarium_voxel_fauna::{Command as FaunaCommand, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel_flora::{
    Command as FloraCommand, Deposit, DepositKind, Flora, FloraConfig, Site, Species, snapshot,
};
use cubarium_voxel_sim::{Sim, SimConfig, prepare_compute_pool};

const V: f64 = 0.25;
const PILE: Site = Site { x: 0, y: 1, z: 0 };
const CROWN: Site = Site { x: 12, y: 1, z: 7 };

fn scene(threads: usize, seed: u64) -> Sim {
    let world = fixture::shaped(
        cubarium_voxel::Config {
            seed,
            voxel_m: V,
            water_backend: WaterBackend::Cpu,
            ..fixture::config(16, 12, 12, Topology::Torus)
        },
        |_, y, _| if y == 1 { Material::Soil } else { Material::Air },
    );
    let mut flora = Flora::new(FloraConfig {
        voxel_m: V,
        plant_slices: 2,
        step_every: 2,
        plant_slice_tile: 0,
        groundcover_field: false,
        litter_kg_per_unit: V * V * V,
        litter_bulk_density_kg_m3: 1.0,
        decomposition: 0.0,
        ..FloraConfig::for_voxel_size(V)
    });
    let species = Species::Springturf;
    let wood = flora.config().species(species).wood_max;
    assert!(flora.apply(&world, FloraCommand::SeedOnFace { site: CROWN, species, wood }));
    flora.expose(&[PILE]);
    let mut fauna = Fauna::new(FaunaConfig::default());
    assert!(fauna.apply(&world, FaunaCommand::IntroduceFounder {
        x: 5,
        z: 3,
        founder: Founder::Browser,
        stores: StartingStores::FULL,
        heading_rad: 0.0,
    }));
    Sim::ambient(world, flora, fauna, SimConfig::with_threads(threads))
}

fn bytes(sim: &Sim) -> [Vec<u8>; 3] {
    [sim.world().save(), snapshot::encode(sim.flora()), sim.fauna().save()]
}

#[test]
fn one_two_and_eight_workers_save_identical_bytes_each_tick_with_pushes() {
    prepare_compute_pool(8);
    for seed in [19, 47] {
        let mut sims = [scene(1, seed), scene(2, seed), scene(8, seed)];
        for tick in 0..6 {
            for sim in &mut sims {
                let flora = sim.flora_mut();
                let cursor = flora.view().touch_cursor();
                if tick % 2 == 0 {
                    assert!(flora.deposit(PILE, Deposit {
                        kind: DepositKind::Litter, organic: 1.25, mineral: 0.0, energy: 0.0,
                    }));
                } else {
                    assert!(flora.take_litter(PILE, f64::MAX).is_some());
                }
                if tick == 1 {
                    assert!(flora.take_foliage(CROWN, f64::MAX).is_some());
                    assert!(!flora.view().touched_since(cursor).unwrap().sight_stands.is_empty());
                }
                assert!(flora.view().touched_since(cursor).unwrap().sight_ground.contains(&PILE));
                sim.step();
            }
            let serial = bytes(&sims[0]);
            for (threads, sim) in [2, 8].into_iter().zip(&sims[1..]) {
                for ((component, actual), expected) in ["world", "flora", "fauna"]
                    .into_iter().zip(bytes(sim)).zip(&serial)
                {
                    assert!(&actual == expected, "{component}, seed {seed}, tick {tick}, workers {threads}");
                }
            }
        }
    }
}

#[test]
fn wood_only_field_drowning_pushes_the_new_pile_before_animal_reads() {
    use cubarium_voxel::Command as Terrain;

    let mut world = fixture::shaped(
        cubarium_voxel::Config { voxel_m: V, water_backend: WaterBackend::Cpu, ..fixture::torus(8, 8, 4) },
        |_, y, _| if y == 1 { Material::Soil } else { Material::Air },
    );
    let mut config = FloraConfig {
        groundcover_field: true,
        groundcover_founder_cover: 0.5,
        groundcover_drown_per_s: 1000.0,
        plant_slices: 2,
        step_every: 2,
        plant_slice_tile: 0,
        dead_wood_kg_per_unit: 4.0 * V * V * V,
        dead_wood_bulk_density_kg_m3: 1.0,
        ..FloraConfig::for_voxel_size(V)
    };
    let species = Species::Springturf;
    let sc = config.species_mut(species);
    sc.alpha = 0.0;
    sc.reserve_cap = 0.0;
    sc.wood_max = 1.0;
    sc.drown_depth_m = 0.25 * V;
    let mut flora = Flora::new(config);
    assert!(flora.apply(&world, FloraCommand::SeedOnFace { site: PILE, species, wood: 1.0 }));
    let ground = flora.view().ground_at(PILE).unwrap();
    assert_eq!(ground.litter + ground.dead_wood + ground.carrion, 0.0);
    let held = flora.view().touch_cursor();

    world.apply(Terrain::AddWater { x: PILE.x.into(), y: PILE.y + 1, z: PILE.z, volume_m3: V * V * V });
    let _step = flora.begin_planned_clocked(&world, 1).expect("the flooded slice is due");
    let view = flora.view();
    let ground = view.ground_at(PILE).unwrap();
    assert_eq!(ground.litter, 0.0);
    assert_eq!(ground.dead_wood, 0.5, "the entire base died onto its face");
    let changes = view.touched_since(held).expect("the sliced prep kept the log");
    assert!(changes.ground_all || changes.sight_ground.contains(&PILE), "the new two-voxel wood pile must reach the prep reader");
}
