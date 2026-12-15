//! **TICK-TAIL, independent pass: a small world crosses its colony ticks the same at any thread
//! count, and the same after a save and load** (mounted in `colony`).
//!
//! The world holds every piece the package changed: a colony on a crowned vaulttree (the
//! scene's reads and territories), a leafy vine in fruit with bellwing larvae on it (the larva
//! field's vine faces, the seedporter's fruit and larvae offers), hungry seedporters facing it,
//! and a bare vine with no reserve; the vines' litter opens new ground slots, several in one tick
//! (asserted: the litter flush's merge). The bare vine did not starve to shedding within the
//! run, so the shed-runner path is not what feeds the flush here. The laws (the package
//! brief): the three saved layers are byte-equal at 1, 2 and 8 threads after every tick; and a
//! world saved on the tick before a colony sample, loaded and stepped across it, saves
//! byte-equal to the twin never saved. Expectations are the twin's own bytes, never a number.

use super::*;
use crate::larva::Cohort;
use crate::{Command, Fauna, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, Face, FaceDir, FloraConfig, Species as Plant, SpurPhase, VineSeed};

type Bytes = (Vec<u8>, Vec<u8>, Vec<u8>);

const WALL: u32 = 12;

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

/// A load as the sim does it (as `load_equal_indep_tests` does it).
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

/// fixture: soil at rows 1–2 at field capacity, a rock wall at x 12 (rows 1–10).
fn world() -> World {
    let mut w = World::empty(VoxelConfig {
        width: 32,
        height: 16,
        depth: 16,
        voxel_m: 0.25,
        seed: 11,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    });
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
        for y in 1..=10 {
            w.apply(WorldCommand::SetMaterial { x: i64::from(WALL), y, z, material: Material::Rock });
        }
    }
    w
}

/// A vine on the wall's `dir` side over `zs`, rows 3–8, every face at `leafiness`: its id.
fn vine(flora: &mut Flora, world: &World, dir: FaceDir, zs: std::ops::Range<u32>, leafiness: f64, reserve: f64) -> u64 {
    let root_x = if dir == FaceDir::NegX { WALL - 1 } else { WALL + 1 };
    let first = Face::new(WALL, 3, zs.start, dir);
    let id = flora
        .seed_vine(world, VineSeed { root: Site { x: root_x, y: 2, z: zs.start }, first, reserve, lineage: None })
        .expect("fixture: a vine");
    for z in zs {
        for y in 3..=8 {
            let f = Face::new(WALL, y, z, dir);
            if f != first {
                assert!(flora.cover_face(world, id, f, leafiness), "fixture: cover {f:?}");
            }
        }
    }
    id
}

fn larvae(fauna: &mut Fauna, host: LarvaHost, site: Site, count: f64) {
    let sc = fauna.config().founder(Founder::Bellwing).core;
    let organic = count * 3.0 * sc.reproduction.egg_organic;
    let c = Cohort { count, organic, mineral: sc.n_tissue * organic, energy: sc.energy_density * organic, age_s: sc.reproduction.incubation_s + 100.0, unfed_s: 0.0, mother: None, dose: 0.0 };
    fauna.introduce_larvae(Founder::Bellwing, host, site, None, c);
}

/// The world at tick 0, driven. Returns the starving vine's id too.
fn scene() -> (World, Flora, Fauna, u64) {
    let world = world();
    let mut flora = Flora::new(FloraConfig::default());
    let leafy = vine(&mut flora, &world, FaceDir::NegX, 2..10, 0.9, 100.0);
    let fv = flora.view();
    let faces: Vec<Face> = fv.cover.iter().filter(|f| f.owner == leafy).map(|f| f.face).collect();
    for (k, f) in faces.into_iter().enumerate() {
        if k % 2 == 0 {
            assert!(flora.set_spur(f, SpurPhase::Fruit, 2e-3 + 1e-4 * (k % 7) as f64), "fixture: fruit");
        }
    }
    // The starving vine: bare faces and no reserve.
    let starving = vine(&mut flora, &world, FaceDir::PosX, 3..13, 0.0, 0.0);
    let wood = flora.config().species(Plant::Vaulttree).wood_max;
    assert!(flora.apply(&world, FloraCommand::Seed { x: 4, z: 8, species: Plant::Vaulttree, wood }), "fixture: a vaulttree");
    assert!(flora.apply(&world, FloraCommand::Seed { x: 22, z: 4, species: Plant::Vaulttree, wood }), "fixture: a second vaulttree");
    let fv = flora.view();
    let tree = fv.stands.iter().find(|s| s.site.x == 4 && s.site.z == 8).expect("the tree");
    let (tree, tree_site) = (tree.id, tree.site);
    assert!(crate::larva::stand_hosts(&fv, fv.stand_at(tree_site).expect("the tree")), "fixture: a crowned vaulttree");

    let mut fauna = Fauna::new(FaunaConfig::default());
    let t = fauna.config().colony;
    fauna
        .introduce_colony(&world, &flora, LarvaHost::Stand(tree), ColonyStart { workers: 2.0 * t.found_workers.max(1.0), pool_workers: 0.0 })
        .expect("fixture: a colony on the tree");
    let root = flora.view().cover.vine(leafy).expect("the vine").root;
    larvae(&mut fauna, LarvaHost::Vine(leafy), root, 300.0);
    larvae(&mut fauna, LarvaHost::Stand(tree), tree_site, 200.0);
    for (x, z, h) in [(10_i64, 5_u32, std::f64::consts::FRAC_PI_2), (9, 8, std::f64::consts::FRAC_PI_2 + 0.3), (6, 3, 0.4)] {
        assert!(fauna.apply(&world, Command::IntroduceFounder { x, z, founder: Founder::Seedporter, stores: StartingStores::HUNGRY, heading_rad: h }), "fixture: a seedporter");
    }
    drive(&mut fauna);
    (world, flora, fauna, starving)
}

fn pool_of_eight() {
    bevy_tasks::ComputeTaskPool::get_or_init(|| bevy_tasks::TaskPoolBuilder::new().num_threads(8).build());
    assert!(crate::par::pool_threads() >= 2, "the compute pool has workers");
}

/// The step counts at which the colony samples are due before the step (the phase reads the
/// tick the layer holds as it steps): from main's own `sample_due` on the stepped twin.
#[test]
fn a_small_world_crosses_its_colony_ticks_alike_at_any_thread_count_and_after_a_load() {
    pool_of_eight();
    let (w0, f0, a0, starving) = scene();
    let stride = stride_ticks(a0.config());
    let start = save(&w0, &f0, &a0);
    let colonies = |fauna: &Fauna| fauna.animals().iter().filter(|a| is_colony(a)).count();
    assert_eq!(colonies(&a0), 1, "fixture: one colony");

    // The twin, never saved, at 1 thread: every tick's bytes, and where samples fall.
    let (mut w, mut f, mut a) = load(&start, 1);
    let ground0 = f.view().ground.len();
    let mut most_opened = 0;
    let mut due = Vec::new();
    let mut twin = Vec::new();
    let mut n = 0;
    while n < 3 * stride + 3 || due.iter().filter(|&&d| d).count() < 2 {
        assert!(n < 40 * stride, "the colony samples within 40 strides");
        due.push(sample_due(&a, stride));
        let before = f.view().ground.len();
        tick(&mut w, &mut f, &mut a, 1);
        most_opened = most_opened.max(f.view().ground.len().saturating_sub(before));
        twin.push(save(&w, &f, &a));
        n += 1;
    }
    let first = due.iter().position(|&d| d).expect("a sample is due");
    // The fixture did what it is for, over the run (from the twin, by counts).
    assert_eq!(colonies(&a), 1, "fixture: the colony lives through the run");
    assert!(f.view().ground.len() > ground0 + 1, "fixture: the starving vine's litter opened slots ({} → {})", ground0, f.view().ground.len());
    // A tick that opened two or more slots: a litter batch with several new sites (the merge).
    assert!(most_opened >= 2, "fixture: a tick opened several ground slots ({most_opened})");
    let _ = starving;

    // 2 and 8 threads: byte-equal after every tick.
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

    // Saved on the step before the first sample (and the one before that, and the sample's own
    // step), loaded, and stepped across it: the twin's bytes after every later tick.
    for at in [first.saturating_sub(2), first.saturating_sub(1), first] {
        for threads in [1, 8] {
            let (mut w, mut f, mut a) = if at == 0 { load(&start, threads) } else { load(&twin[at - 1], threads) };
            for (k, want) in twin.iter().enumerate().skip(at) {
                tick(&mut w, &mut f, &mut a, threads);
                let got = save(&w, &f, &a);
                assert!(got == *want, "loaded before step {at} at {threads} threads: tick {k} differs");
            }
        }
    }
}
