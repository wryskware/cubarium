use cubarium_voxel::{Command, Config, Material, Topology, World};
use cubarium_voxel_colony::{JobKind, colonist, designate::Blocked, jobs::gather, place_store, state};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Founder};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site};
use cubarium_voxel_sim::{Sim, SimConfig, edit::At};

const V: f64 = 0.125;
const WIDTH: u32 = 24;
const FLOOR: u32 = 4;
const Z: u32 = 8;

fn shelf() -> World {
    let mut world = World::empty(Config {
        width: WIDTH, depth: 16, height: 28, voxel_m: V, topology: Topology::Torus,
        day: cubarium_voxel::weather::DayClock {
            mode: cubarium_voxel::weather::DayMode::Off, ..Default::default()
        },
        ..Config::default()
    });
    for x in 0..WIDTH {
        let top = match x {
            0 | 8..=15 => FLOOR + 1,
            1..=7 => FLOOR + 3,
            _ => FLOOR,
        };
        for z in 0..16 {
            for y in 1..=top {
                world.apply(Command::SetMaterial { x: i64::from(x), y, z, material: Material::Rock });
            }
        }
    }
    world
}

fn follows_gather_route(wound: f64) -> (Option<u32>, Option<u32>, Site, f64) {
    let world = shelf();
    let mut config = FaunaConfig::default();
    let phys = &mut config.founders[Founder::Colonist.index()];
    phys.adult_width_m = 2.0 * V;
    phys.step_up_m = 2.0 * V;
    phys.step_down_m = 4.0 * V;
    let phys = *phys;
    let graph = config.walking_graph(&world.view(), &phys);
    let start = Site { x: WIDTH - 1, y: FLOOR, z: Z };
    let log = Site { x: 0, y: FLOOR + 1, z: Z };
    let from = graph.face(start).expect("foothold");
    let to = graph.face(log).expect("shelf");
    assert_eq!(graph.path(from, to, 1), Some(vec![from, to]));

    config.founding.arrival_body = 1.0;
    config.predation.wound_heal_per_s = 0.0;
    config.settlement.reach_m = 0.025;
    config.settlement.travel_progress_s = 0.5;
    config.settlement.gather.wood_s_per_org = 0.1;
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config),
        SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    assert!(sim.flora_mut().deposit_recycled(log, Deposit {
        kind: DepositKind::DeadWood, organic: 3.0, mineral: 0.03, energy: 40.0,
    }));
    let id = sim.spawn_colonist(At::Face { x: start.x, y: start.y, z: start.z },
        std::f64::consts::FRAC_PI_2).expect("placed at the shelf's foot");
    sim.fauna_mut().body_mut(id).wound = wound;
    place_store(sim.fauna_mut(), [0.5 * V, f64::from(log.y + 1) * V, (f64::from(Z) + 0.5) * V],
        V, 40.0).expect("store");
    let order = gather::designate(sim.fauna_mut(), vec![log]).expect("wood gathering order");

    let mut assigned = false;
    let mut dropped_at = None;
    let no_progress = Blocked::ALL.iter().position(|&b| b == Blocked::NoProgress).unwrap();
    for tick in 1..=60 {
        sim.step();
        assigned |= colonist(sim.fauna(), id).unwrap().1.kind == JobKind::Gather;
        if state(sim.fauna()).designations.get(order).is_some_and(|d| d.reasons[no_progress] > 0) {
            dropped_at.get_or_insert(tick);
        }
        let body = sim.fauna().view().animal(id).copied().unwrap();
        if body.site == log {
            assert!(assigned, "the gather order must be the source of motion");
            return (Some(tick), dropped_at, body.site, body.pose.x);
        }
    }
    assert!(assigned, "the gather order should be assigned");
    let body = sim.fauna().view().animal(id).copied().unwrap();
    (None, dropped_at, body.site, body.pose.x)
}

#[test]
fn a_wounded_colonist_can_follow_the_same_shelf_route_as_an_unwounded_one() {
    let healthy = follows_gather_route(0.0);
    let wounded = follows_gather_route(0.5);
    println!("(arrival tick, first no-progress tick, end site, end x)\nhealthy {healthy:?}\nwounded {wounded:?}");
    assert!(healthy.0.is_some(), "unwounded control should reach the shelf");
    assert!(wounded.0.is_some(), "the offered route must work at the wounded pace");
}
