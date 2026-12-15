//! **APP-SHARES-TESTS (independent pass): a renderer holding its shares changes no saved
//! byte.** The app's copier takes, each tick, the published cover
//! (`RenderCover::read`), the carried burrs and the animals' render inputs, and holds them
//! while the sim steps (a packet in flight; sometimes several ticks old). Main's law: nothing
//! the simulation saves depends on whether a reader holds anything. So a sim stepped with a
//! holder and its twin stepped with none save the same world, plant and animal bytes after
//! every tick, on the display's overlapped schedule, at 1, 2 and 8 threads. Mid-run both twins
//! are saved and loaded the same way (like with like: a loaded world is compared with a loaded
//! world), and the holder keeps a publication of the pre-load layer across the load.
//!
//! The world: a plain with a rock wall, a latticevine flood-filled over its west face with a
//! third of the faces in flower (beacons for the flyers), bloomcrowns and lanternberries on the
//! plain, bellwings and browsers about; the plant layer on a spread clock (stepped in slices, the
//! beacons patched from the change list between plant steps).

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_fauna::{Command as FaunaCommand, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel_flora::{Command as FloraCommand, Face, FaceDir, Flora, FloraConfig, RenderCover, Site, Species, SpurPhase, VineSeed};
use cubarium_voxel_sim::{saved, Sim, SimConfig};

const V: f64 = 0.25;
const W: u32 = 24;
const D: u32 = 12;
const TOP: u32 = 2;
const WALL: u32 = 14;

type Bytes = (Vec<u8>, Vec<u8>, Vec<u8>);

fn bytes(sim: &Sim) -> Bytes {
    (sim.world().save(), cubarium_voxel_flora::snapshot::encode(sim.flora()), sim.fauna().save())
}

fn start() -> Bytes {
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: 10,
        depth: D,
        voxel_m: V,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..W {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    for z in 1..D - 1 {
        for y in TOP + 1..=TOP + 4 {
            world.apply(WorldCommand::SetMaterial { x: i64::from(WALL), y, z, material: Material::Rock });
        }
    }
    let mut flora = Flora::new(FloraConfig { voxel_m: V, step_every: 4, plant_slices: 4, ..FloraConfig::default() });
    let first = Face::new(WALL, TOP + 1, 2, FaceDir::NegX);
    let id = flora.seed_vine(&world, VineSeed { root: Site { x: WALL - 1, y: TOP, z: 2 }, first, reserve: 1.0, lineage: None }).expect("fixture: the vine");
    for _ in 0..4 {
        for z in 1..D - 1 {
            for y in TOP + 1..=TOP + 4 {
                let _ = flora.cover_face(&world, id, Face::new(WALL, y, z, FaceDir::NegX), 1.0);
            }
        }
    }
    let faces: Vec<Face> = flora.view().cover.iter().map(|c| c.face).collect();
    assert!(faces.len() >= 20, "fixture: the wall covered ({})", faces.len());
    let nectar = flora.config().latticevine.nectar_per_flower();
    for (k, &f) in faces.iter().enumerate() {
        if k % 3 == 0 {
            assert!(flora.set_spur(f, SpurPhase::Flower, nectar));
        }
    }
    for (k, x) in [3i64, 6, 9, 4, 8].into_iter().enumerate() {
        let species = if k % 2 == 0 { Species::Bloomcrown } else { Species::Lanternberry };
        let wood = flora.config().species(species).wood_max * 0.6;
        assert!(flora.apply(&world, FloraCommand::Seed { x, z: 2 + 2 * k as u32, species, wood }), "fixture: a stand");
    }
    let mut fauna = Fauna::new(FaunaConfig::default());
    for (k, founder) in [Founder::Bellwing, Founder::Bellwing, Founder::Bellwing, Founder::Browser].into_iter().enumerate() {
        let (x, z) = (WALL as i64 - 3 - k as i64, 3 + 2 * k as u32);
        assert!(fauna.apply(&world, FaunaCommand::IntroduceFounder { x, z, founder, stores: StartingStores::FULL, heading_rad: 0.5 * k as f64 }), "fixture: a founder");
    }
    (world.save(), cubarium_voxel_flora::snapshot::encode(&flora), fauna.save())
}

fn load(b: &Bytes, threads: usize) -> Sim {
    let (w, f, a) = saved::decode(&b.0, &b.1, &b.2, &[]).expect("the save reads back");
    Sim::new(w, f, a, SimConfig { threads, overlap: true, water_every: 1 }, None)
}

/// What the app's copier takes from the sim for one packet.
type Reader = (std::sync::Arc<cubarium_voxel_flora::Cover>, std::sync::Arc<Vec<cubarium_voxel_flora::Burr>>, cubarium_voxel_fauna::RenderInputs);

fn check(threads: usize) {
    cubarium_voxel_sim::prepare_compute_pool(threads);
    let s = start();
    let (mut lone, mut held) = (load(&s, threads), load(&s, threads));
    let mut publication = RenderCover::default();
    // Packets in flight: the newest each tick, and every fifth tick's kept for three ticks more.
    let mut old: Vec<(u32, Reader)> = Vec::new();
    let take = |p: &mut RenderCover, sim: &Sim| -> Reader { (p.read(sim.flora()), sim.flora().shared_burrs(), sim.fauna().render_inputs()) };
    let nectar = |sim: &Sim| sim.flora().view().cover.iter().map(|c| c.nectar).sum::<f64>();
    let first_nectar = nectar(&held);
    for tick in 1..=64u32 {
        let reader = take(&mut publication, &held);
        if tick % 5 == 0 {
            old.push((tick, take(&mut publication, &held)));
        }
        old.retain(|(at, _)| tick - at <= 3);
        lone.step();
        held.step();
        drop(reader);
        let (want, got) = (bytes(&lone), bytes(&held));
        for (name, a, b) in [("world", &want.0, &got.0), ("plants", &want.1, &got.1), ("animals", &want.2, &got.2)] {
            assert!(a == b, "{threads} threads, tick {tick}: the {name} bytes differ with a reader holding the shares");
        }
        if tick == 32 {
            // Both saved and loaded the same way; a publication of the pre-load layer held across.
            old.push((tick, take(&mut publication, &held)));
            lone = load(&want, threads);
            held = load(&got, threads);
        }
    }
    let v = held.flora().view();
    assert!(nectar(&held) != first_nectar || v.ledger.flower_visits.iter().sum::<u64>() > 0, "fixture: the flowers were read and moved");
    assert!(held.fauna().view().animals.len() >= 3, "fixture: the animals lived on");
}

#[test]
fn held_shares_change_no_saved_byte_1_thread() {
    check(1);
}

#[test]
fn held_shares_change_no_saved_byte_2_threads() {
    check(2);
}

#[test]
fn held_shares_change_no_saved_byte_8_threads() {
    check(8);
}
