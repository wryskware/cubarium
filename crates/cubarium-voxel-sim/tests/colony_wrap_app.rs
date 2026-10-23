//! WRAP-APP (implementer's check; the independent pass is a test-author's): colony steering and
//! a dig order straddling both seams of a torus complete. A colonist on a small flat torus digs
//! the four soil cells round the corner `(0, 0)` — one on each side of the x seam, the z seam
//! and both — every one becomes air and the colony's books close. Tiny world at the shipped
//! 0.125 m voxel, the work times set short here (explicit inputs, never the shipped values).
//! Run in a debug build (the plan's §1.3 aliasing hazard).

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World};
use cubarium_voxel_colony::jobs::dig;
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{Sim, SimConfig};

const V: f64 = 0.125;
const W: u32 = 32;
const D: u32 = 32;
const FLOOR: u32 = 3;

fn world() -> World {
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: 24,
        depth: D,
        voxel_m: V,
        topology: Topology::Torus,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..W {
            for y in 1..=FLOOR {
                let m = if y == FLOOR { Material::Soil } else { Material::Rock };
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: m });
            }
        }
    }
    world
}

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let s = &mut c.settlement;
    s.edit_period_s = 0.05;
    s.occupied_retry_s = 1.0;
    s.dig.dig_rock_s = 0.2;
    s.dig.dig_soil_s = 0.1;
    s.dig.dump_s = 0.05;
    s.dig.load_cells = 8;
    c
}

#[test]
fn a_dig_round_the_corner_of_a_torus_completes() {
    let mut sim = Sim::new(world(), Flora::new(FloraConfig::default()), Fauna::new(config()), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    let id = sim.spawn_colonist(At::Face { x: 3, y: FLOOR, z: 3 }, 0.0).expect("a colonist");
    let cells = vec![[W - 1, FLOOR, D - 1], [0, FLOOR, D - 1], [W - 1, FLOOR, 0], [0, FLOOR, 0]];
    let d = dig::designate_dig(sim.fauna_mut(), cells.clone()).unwrap();
    let air = |sim: &Sim| cells.iter().all(|&c| sim.world().view().material_at(i64::from(c[0]), c[1], c[2]) == Material::Air);
    assert!(cells.iter().all(|&c| sim.world().view().material_at(i64::from(c[0]), c[1], c[2]) == Material::Soil), "fixture: soil to dig");
    for _ in 0..2400 {
        sim.step();
        if air(&sim) {
            break;
        }
    }
    let at: Vec<_> = sim.fauna().view().animals.iter().map(|a| (a.id, a.site, a.pose.x / V, a.pose.z / V)).collect();
    let state = cubarium_voxel_colony::state(sim.fauna());
    assert!(air(&sim), "the corner's four cells dug; colonist at {at:?}; designation {:?}", state.designations.get(d));
    assert!(sim.fauna().view().animals.iter().any(|a| a.id == id), "the colonist lives");
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    assert_eq!(r.out_of(1e-9), None, "the colony's books close");
}
