//! **TICK-TAIL-2, independent pass: a world with every changed path crosses its colony ticks
//! alike at 1, 2 and 8 threads and after a save and load** (mounted in `colony`).
//!
//! The world: a long fruiting vine wall (over 512 fruit faces in a hungry seedporter's sight,
//! so its face tests, line tests and patch sums split on the pool inside the parallel act
//! pass), flowering faces with lanternjaws beside them by day (the flower ambush's grown
//! field), hungry seedporters and bellwing larvae on the vine (the catch foray's grown field,
//! the larvae merged into offers), a colony on a crowned vaulttree and one on the vine (host
//! loss's stand set, the budget's stand index, the vine reads). The law (the package brief):
//! the three saved layers are byte-equal at 1, 2 and 8 threads after every tick, and a world
//! saved before a colony sample, loaded and stepped across it, saves as the twin never saved.
//! Expectations are the 1-thread twin's own bytes, never a number. Colonists and piles live in
//! `cubarium-voxel-colony`, outside this crate: the pile surface is tested there on its own.

use super::*;
use crate::larva::Cohort;
use crate::{Activity, Command, Fauna, StartingStores};
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, Face, FaceDir, FloraConfig, Species as Plant, SpurPhase, VineSeed};

type Bytes = (Vec<u8>, Vec<u8>, Vec<u8>);

const WALL: u32 = 24;
const DEPTH: u32 = 64;

fn save(world: &World, flora: &Flora, fauna: &Fauna) -> Bytes {
    (world.save(), cubarium_voxel_flora::snapshot::encode(flora), fauna.save())
}

fn drive(fauna: &mut Fauna) {
    let teachers = fauna.config.teachers;
    let bodies: Vec<(u64, Founder)> = fauna.animals().iter().filter_map(|a| a.founder.map(|f| (a.id, f))).collect();
    for (id, f) in bodies {
        fauna.set_controller(id, crate::heuristic(f, teachers));
    }
}

fn load(b: &Bytes, threads: usize) -> (World, Flora, Fauna) {
    let world = World::load(&b.0).expect("world loads");
    let flora = cubarium_voxel_flora::snapshot::decode_in_world(&b.1, &world).expect("flora loads");
    let mut fauna = Fauna::load(&b.2).expect("fauna loads");
    fauna.prepare_routes(&world.view(), threads);
    drive(&mut fauna);
    (world, flora, fauna)
}

fn tick(world: &mut World, flora: &mut Flora, fauna: &mut Fauna, threads: usize) {
    world.step();
    flora.step_clocked(world, threads);
    fauna.step_with(world, flora, threads);
}

/// fixture: soil rows 1–2 at field capacity, a rock wall at x 24 (rows 1–13), by day.
fn world() -> World {
    let mut w = World::empty(VoxelConfig { width: 48, height: 16, depth: DEPTH, voxel_m: 0.25, seed: 17, day: DayClock { start_hour: 10.0, ..DayClock::default() }, soil_hold_deg: 0.0, ..VoxelConfig::default() });
    let c = w.config().clone();
    let m = cubarium_voxel::Materials::DEFAULT;
    let water = m.field_capacity(Material::Soil) * m.pore_capacity(Material::Soil) * c.voxel_volume();
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            for y in 1..=2 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: water });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for y in 1..=13 {
            w.apply(WorldCommand::SetMaterial { x: i64::from(WALL), y, z, material: Material::Rock });
        }
    }
    w
}

fn larvae(fauna: &mut Fauna, host: LarvaHost, site: Site, count: f64) {
    let sc = fauna.config().founder(Founder::Bellwing).core;
    let organic = count * 3.0 * sc.reproduction.egg_organic;
    let c = Cohort { count, organic, mineral: sc.n_tissue * organic, energy: sc.energy_density * organic, age_s: sc.reproduction.incubation_s + 100.0, unfed_s: 0.0, mother: None, dose: 0.0 };
    fauna.introduce_larvae(Founder::Bellwing, host, site, None, c);
}

fn scene() -> (World, Flora, Fauna) {
    let world = world();
    let mut flora = Flora::new(FloraConfig::default());
    // The fruit wall on the −x side: rows 3–12 over every z, in fruit but every seventh face,
    // which flowers.
    let first = Face::new(WALL, 3, 0, FaceDir::NegX);
    let wall = flora.seed_vine(&world, VineSeed { root: Site { x: WALL - 1, y: 2, z: 0 }, first, reserve: 100.0, lineage: None }).expect("fixture: a vine");
    let mut faces = vec![first];
    for z in 0..DEPTH {
        for y in 3..=12 {
            let f = Face::new(WALL, y, z, FaceDir::NegX);
            if f != first {
                assert!(flora.cover_face(&world, wall, f, 0.4 + 0.5 * ((y + z) % 3) as f64 / 2.0), "fixture: cover {f:?}");
                faces.push(f);
            }
        }
    }
    for (k, &f) in faces.iter().enumerate() {
        let (phase, stock) = if k % 7 == 3 { (SpurPhase::Flower, 2e-4) } else { (SpurPhase::Fruit, 1e-3 * (1.0 + 0.3 * (k % 5) as f64)) };
        assert!(flora.set_spur(f, phase, stock), "fixture: spur on {f:?}");
    }
    let wood = flora.config().species(Plant::Vaulttree).wood_max;
    assert!(flora.apply(&world, FloraCommand::Seed { x: 8, z: 20, species: Plant::Vaulttree, wood }), "fixture: a vaulttree");
    let fv = flora.view();
    let tree = fv.stands.iter().find(|s| s.site.x == 8 && s.site.z == 20).expect("the tree");
    let (tree, tree_site) = (tree.id, tree.site);
    assert!(crate::larva::stand_hosts(&fv, fv.stand_at(tree_site).expect("the tree")), "fixture: a crowned vaulttree");

    let mut config = FaunaConfig::default();
    config.founders[Founder::Lanternjaw.index()].active = Activity::Always;
    config.founders[Founder::Seedporter.index()].active = Activity::Always;
    let mut fauna = Fauna::new(config);
    let t = fauna.config().colony;
    fauna.introduce_colony(&world, &flora, LarvaHost::Stand(tree), ColonyStart { workers: 2.0 * t.found_workers.max(1.0), pool_workers: 0.0 }).expect("fixture: a colony on the tree");
    fauna.introduce_colony(&world, &flora, LarvaHost::Vine(wall), ColonyStart { workers: 2.0 * t.found_workers.max(1.0), pool_workers: 0.0 }).expect("fixture: a colony on the vine");
    larvae(&mut fauna, LarvaHost::Vine(wall), Site { x: WALL - 1, y: 2, z: 0 }, 300.0);
    larvae(&mut fauna, LarvaHost::Stand(tree), tree_site, 200.0);
    let half_pi = std::f64::consts::FRAC_PI_2;
    for (x, z, h) in [(10_i64, 32_u32, half_pi), (14, 16, half_pi + 0.2), (18, 48, half_pi - 0.2), (6, 40, half_pi)] {
        assert!(fauna.apply(&world, Command::IntroduceFounder { x, z, founder: Founder::Seedporter, stores: StartingStores::HUNGRY, heading_rad: h }), "fixture: a seedporter");
    }
    for (x, z) in [(22_i64, 10_u32), (21, 50), (16, 30)] {
        assert!(fauna.apply(&world, Command::IntroduceFounder { x, z, founder: Founder::Lanternjaw, stores: StartingStores::HUNGRY, heading_rad: half_pi }), "fixture: a lanternjaw");
    }
    drive(&mut fauna);
    (world, flora, fauna)
}

#[test]
fn a_world_with_every_changed_path_steps_alike_at_any_thread_count_and_after_a_load() {
    bevy_tasks::ComputeTaskPool::get_or_init(|| bevy_tasks::TaskPoolBuilder::new().num_threads(8).build());
    assert_eq!(crate::par::pool_threads(), 8, "the pool was built with 8 workers (one process per test)");
    let (w0, f0, a0) = scene();
    let stride = stride_ticks(a0.config());
    let start = save(&w0, &f0, &a0);
    let colonies = |fauna: &Fauna| fauna.animals().iter().filter(|a| is_colony(a)).count();
    assert_eq!(colonies(&a0), 2, "fixture: two colonies");
    // A hungry seedporter has over two pool jobs of fruit in sight at the start.
    {
        let (view, fv) = (w0.view(), f0.view());
        let phys = *a0.config().founder(Founder::Seedporter);
        let range = phys.senses.sight_range_m(true) * phys.senses.sight_still_fraction.max(0.0);
        let most = (0..a0.animals().len()).filter(|&i| a0.animals()[i].founder == Some(Founder::Seedporter)).filter_map(|i| crate::step::glider_fruit_candidates(&a0, i, &view, &fv, range)).map(|v| v.len()).max().unwrap_or(0);
        assert!(most >= 512, "fixture: a seedporter sees {most} fruit offers");
    }

    // The twin at 1 thread: every tick's bytes, and where the samples fall.
    let (mut w, mut f, mut a) = load(&start, 1);
    let mut due = Vec::new();
    let mut twin = Vec::new();
    let mut n = 0;
    while n < 2 * stride + 2 || due.iter().filter(|&&d| d).count() < 2 {
        assert!(n < 40 * stride, "the colonies sample within 40 strides");
        due.push(sample_due(&a, stride));
        tick(&mut w, &mut f, &mut a, 1);
        twin.push(save(&w, &f, &a));
        n += 1;
    }
    let first = due.iter().position(|&d| d).expect("a sample is due");
    let second = first + 1 + due[first + 1..].iter().position(|&d| d).expect("a second sample is due");
    let led = a.view().ledger;
    eprintln!("TICK-TAIL-2 world: {n} ticks, samples before steps {first} and {second}, lanternjaw waits {} travels {}", led.hunt_wait_samples, led.hunt_travel_samples);

    for threads in [2, 8] {
        let (mut w, mut f, mut a) = load(&start, threads);
        for (k, want) in twin.iter().enumerate() {
            tick(&mut w, &mut f, &mut a, threads);
            let got = save(&w, &f, &a);
            assert!(got.0 == want.0, "{threads} threads, tick {k}: the world differs");
            assert!(got.1 == want.1, "{threads} threads, tick {k}: the plants differ");
            assert!(got.2 == want.2, "{threads} threads, tick {k}: the animals differ");
        }
    }
    // Saved on the step before the second sample (mid-run), loaded at 8 threads, stepped across it.
    let at = second - 1;
    assert!(at >= 2, "fixture: the load is mid-run");
    let (mut w, mut f, mut a) = load(&twin[at - 1], 8);
    for (k, want) in twin.iter().enumerate().skip(at) {
        tick(&mut w, &mut f, &mut a, 8);
        assert!(save(&w, &f, &a) == *want, "loaded before step {at} at 8 threads: tick {k} differs");
    }
}
