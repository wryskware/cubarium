//! J-GATHER implementer's smoke (the independent test pass follows): a colonist given a gather
//! designation over a site holding dead wood gathers it, carries it to a dev-placed store and
//! stores it; the colony's books, the plants' and the cross-layer equalities close on the way.
//! A tiny flat dry world, day clock off, no plants but the laid log, work time made short by
//! the knob so the trip fits in a few hundred ticks.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{jobs::gather, place_store, state, BioFood, JobKind, LotKey};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{Sim, SimConfig};

const SUPPORT_Y: u32 = 2;
const V: f64 = 0.25;

fn flat_world(w: u32, d: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width: w,
        height: 12,
        depth: d,
        voxel_m: V,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..d {
        for x in 0..w {
            for y in 1..=SUPPORT_Y {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

#[test]
fn a_gatherer_takes_dead_wood_to_the_store_and_the_books_close() {
    let mut config = FaunaConfig::default();
    config.settlement.gather.wood_s_per_org = 0.2;
    let mut sim = Sim::new(flat_world(32, 12), Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    let log = Site { x: 10, y: SUPPORT_Y, z: 6 };
    let wood = 3.0;
    assert!(sim.flora_mut().deposit_recycled(log, Deposit { kind: DepositKind::DeadWood, organic: wood, mineral: 0.03, energy: 40.0 }), "the log is laid");
    let id = sim.spawn_colonist(At::Face { x: 6, y: SUPPORT_Y, z: 6 }, 0.0).expect("a colonist");
    let store = place_store(sim.fauna_mut(), [14.5 * V, f64::from(SUPPORT_Y + 1) * V, 6.5 * V], V, 40.0).expect("a store");
    gather::designate(sim.fauna_mut(), vec![log]).expect("a gather designation");
    let mut gathered = false;
    for t in 0..600 {
        sim.step();
        let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
        assert!(r.out_of(1e-9).is_none(), "tick {t}: {:?}", r.out_of(1e-9));
        let (_, job, _, _) = cubarium_voxel_colony::colonist(sim.fauna(), id).expect("the colonist");
        gathered |= job.kind == JobKind::Gather;
        let s = state(sim.fauna());
        if s.stores.get(store).and_then(|s| s.lot(LotKey::Bio(BioFood::Wood))).is_some_and(|h| h.stock.qty() > 0.0) {
            eprintln!("smoke: stored at tick {t}");
            break;
        }
    }
    assert!(gathered, "the assignment pass handed out the gather");
    let s = state(sim.fauna());
    let stored = s.stores.get(store).and_then(|s| s.lot(LotKey::Bio(BioFood::Wood))).map_or(0.0, |h| h.stock.qty());
    assert!(stored > 0.0, "wood reached the store");
    eprintln!("smoke: stored {stored} of {wood}; log left {:?}", sim.flora().view().ground_at(log).map(|g| g.dead_wood));
    assert!(stored <= wood + 1e-9, "no more than the log held");
}
