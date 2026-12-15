//! **LOAD-EQUAL-TESTS (independent pass), the sim's own load path.** A world saved and read
//! back as the sim reads a save (`saved::decode` / `saved::decode_fauna`, then `Sim::new`)
//! steps as the same `Sim` never saved: the three layers' bytes after every tick are the
//! never-saved twin's. The colony rides in the animal layer's save trailer, so a colonist with
//! a job in flight is part of the law too. The live sweep also carries ambient senses.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use colony::{JobKind, Target};
use cubarium_voxel_fauna::{BodySpec, Command as FaunaCommand, Fauna, FaunaConfig, Founder, Placed, SettlementConfig, Spot, StartingStores};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site};
use cubarium_voxel_sim::{saved, ScheduleMode, Sim, SimConfig};

const V: f64 = 0.25;
const DEPTH: u32 = 12;
const TOP: u32 = 2;

type Bytes = (Vec<u8>, Vec<u8>, Vec<u8>);

fn bytes(sim: &Sim) -> Bytes {
    (sim.world().save(), cubarium_voxel_flora::snapshot::encode(sim.flora()), sim.fauna().save())
}

fn flat_world(width: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width,
        height: 8,
        depth: DEPTH,
        voxel_m: V,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    });
    for z in 0..DEPTH {
        for x in 0..width {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// Which tick each layer first differs from the twin's, stepping `sim` `after` ticks from
/// `at` beside `kept`; `None` when all agree.
fn first_difference(sim: &mut Sim, kept: &[Bytes], at: usize, after: usize) -> Option<(usize, Vec<&'static str>)> {
    for t in 1..=after {
        sim.step();
        let got = bytes(sim);
        let want = &kept[at + t];
        let bad: Vec<&str> =
            [("world", got.0 == want.0), ("plants", got.1 == want.1), ("animals", got.2 == want.2)].iter().filter(|x| !x.1).map(|x| x.0).collect();
        if !bad.is_empty() {
            return Some((t, bad));
        }
    }
    None
}

/// **A colony with a job in flight, saved and loaded, works on as the colony never saved.**
/// Two colonists on a plain (static schedule, as the colony's own gather tests run them), a
/// log designated for gathering and a store to carry it to: the twin runs 400 ticks; every
/// tenth tick's save in which a colonist is at work (job not idle, or a load in its hands) is
/// read back through the sim's colony-aware decoder and stepped 60 ticks beside the twin.
#[test]
fn a_colony_with_a_job_in_flight_saved_and_loaded_works_on_as_never_saved() {
    let mut k = SettlementConfig::default();
    k.units.wood = 1.0;
    k.trip_margin = 0.0;
    k.gather.wood_s_per_org = 0.1;
    k.sleep.go_below = 0.0;
    let config = FaunaConfig { settlement: k, ..FaunaConfig::default() };
    let world = flat_world(32);
    let flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(config);
    let mut ids = Vec::new();
    for (x, z) in [(6u32, 6u32), (8, 3)] {
        match fauna.place_body(&world, &flora, Founder::Browser, Spot::Face(Site { x, y: TOP, z }), BodySpec { fullness: Some(1.0), ..BodySpec::default() }) {
            Ok(Placed::Body { id, .. }) => ids.push(id),
            other => panic!("fixture: a body: {other:?}"),
        }
    }
    let cfg = SimConfig { threads: 1, overlap: false, water_every: 1 };
    let mut sim = Sim::new(world, flora, fauna, cfg, None);
    sim.set_mode(ScheduleMode::Static);
    for &id in &ids {
        sim.make_colonist(id).unwrap();
    }
    let log = Site { x: 12, y: TOP, z: 6 };
    assert!(sim.flora_mut().deposit_recycled(log, Deposit { kind: DepositKind::DeadWood, organic: 6.0, mineral: 0.06, energy: 80.0 }));
    colony::place_store(sim.fauna_mut(), [16.5 * V, f64::from(TOP + 1) * V, 6.5 * V], V, 100.0).unwrap();
    let d = colony::jobs::gather::designate(sim.fauna_mut(), vec![log]).unwrap();
    let run = 400usize;
    let mut kept = vec![bytes(&sim)];
    let mut busy = vec![false];
    for _ in 0..run + 60 {
        sim.step();
        kept.push(bytes(&sim));
        let at_work = ids.iter().any(|&id| colony::colonist(sim.fauna(), id).is_some_and(|c| c.1.kind != JobKind::Idle || c.2.load.is_some()));
        busy.push(at_work || colony::state(sim.fauna()).claims.holder(Target::Designation(d)).is_some());
    }
    let mut fails = Vec::new();
    let mut loaded = 0;
    for at in (10..=run).step_by(10) {
        if !busy[at] {
            continue;
        }
        let b = &kept[at];
        let world = World::load(&b.0).expect("world");
        let flora = cubarium_voxel_flora::snapshot::decode_in_world(&b.1, &world).expect("plants");
        let fauna = saved::decode_fauna(&b.2).expect("animals and colony");
        let mut s = Sim::new(world, flora, fauna, cfg, None);
        s.set_mode(ScheduleMode::Static);
        if let Some(d) = first_difference(&mut s, &kept, at, 60) {
            fails.push(format!("saved at tick {at}: {:?} differ {} ticks after the load", d.1, d.0));
        }
        loaded += 1;
    }
    assert!(loaded >= 5, "fixture: the colonists at work at five saves or more ({loaded})");
    assert!(fails.is_empty(), "{} of {loaded} loads differ from the colony never saved:\n{}", fails.len(), fails.join("\n"));
}

/// A flood and fresh litter within the first water-map period. Replay the
/// same external inputs in both histories when the checkpoint precedes them.
fn change_sources(sim: &mut Sim) {
    if sim.world().tick() == 16 {
        // The three fields now have different ages. Lose a support face
        // before the next phase, including checkpoints while graphs are stale.
        sim.world_mut().apply(WorldCommand::SetMaterial { x: 4, y: TOP, z: 0, material: Material::Air });
    }
    if sim.world().tick() == 12 {
        let volume_m3 = sim.world().config().voxel_volume();
        sim.world_mut().apply(WorldCommand::AddWater { x: 32, y: TOP + 1, z: 5, volume_m3 });
        assert!(sim.flora_mut().deposit(Site { x: 3, y: TOP, z: 0 },
            Deposit { kind: DepositKind::Litter, organic: 1.0, mineral: 0.02, energy: 2.0 }));
    }
}

/// **The app's load path on the live schedule**: founders of several lineages and a
/// Veilhound pack on a plain, the display's schedule (overlap on) at two threads. Each 10th
/// tick's save of 150 is read through `saved::decode` (the layers, the colony, every body's
/// heuristic put back: what `create::populate` does for a restored layer) into a fresh
/// `Sim::new` (its routes and scent prepared) and stepped 30 ticks beside the twin.
#[test]
fn the_sims_load_path_steps_as_the_sim_never_saved() {
    let world = flat_world(40);
    let flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(FaunaConfig::default());
    for (k, founder) in [Founder::Blind, Founder::Browser, Founder::Lanternjaw, Founder::Capgnawer, Founder::Browser, Founder::Blind, Founder::RippleSnail]
        .into_iter()
        .enumerate()
    {
        let x = 3 + 5 * k as i64;
        fauna.apply(&world, FaunaCommand::IntroduceFounder { x, z: (k as u32 * 5) % DEPTH, founder, stores: StartingStores::FULL, heading_rad: 0.4 * k as f64 });
    }
    fauna.apply(&world, FaunaCommand::FoundPack { den: Site { x: 20, y: TOP, z: 6 }, founder: Founder::Chorister, stores: StartingStores::FULL, heading_rad: 0.0 });
    assert!(fauna.view().animals.len() >= 6, "fixture: the bodies stand ({})", fauna.view().animals.len());
    cubarium_voxel_sim::habitat::reinstall_heuristics(&mut fauna);
    let cfg = SimConfig { threads: 2, overlap: true, water_every: 1 };
    let mut sim = Sim::ambient(world, flora, fauna, cfg);
    let run = 150usize;
    let mut kept = vec![bytes(&sim)];
    for _ in 0..run + 30 {
        change_sources(&mut sim);
        sim.step();
        kept.push(bytes(&sim));
    }
    assert_ne!(kept[0].2, kept[run].2, "fixture: the animals moved");
    let mut fails = Vec::new();
    for at in (0..=run).filter(|at| at % 10 == 0 || (10..30).contains(at)) {
        let b = &kept[at];
        let (world, flora, fauna) = saved::decode(&b.0, &b.1, &b.2, &[]).expect("the save reads");
        let mut s = Sim::ambient(world, flora, fauna, cfg);
        for t in 1..=30 {
            change_sources(&mut s);
            s.step();
            if bytes(&s) != kept[at + t] {
                fails.push(format!("save at {at} differs at {}", at + t));
                break;
            }
        }
    }
    assert!(fails.is_empty(), "{} loads differ from the sim never saved:\n{}", fails.len(), fails.join("\n"));
}

/// The controller turns by its chemical receptor's signal. The held action in the
/// animal save then exposes a different reading even when a teacher would ignore it.
struct CueReader(usize);

impl cubarium_voxel_fauna::Controller for CueReader {
    fn drive(&mut self, observation: &[f64]) -> cubarium_voxel_fauna::Response {
        cubarium_voxel_fauna::Response::Bounded(cubarium_voxel_fauna::Actions {
            turn: observation[self.0], ..cubarium_voxel_fauna::Actions::REST
        })
    }

    fn reset(&mut self) {}
}

fn cue_load(founder: Founder, module: &str, at: usize) {
    use cubarium_voxel_flora::{Command, Species};
    cubarium_voxel_sim::prepare_compute_pool(8);
    let mut serial = Vec::new();
    for threads in [1, 2, 8] {
        let world = flat_world(16);
        let flora = Flora::new(FloraConfig { film_seed_per_m2: 1.0, film_graze_refuge: 0.0, ..FloraConfig::default() });
        let mut fauna = Fauna::new(FaunaConfig::default());
        let site = Site { x: 8, y: TOP, z: 6 };
        assert!(fauna.apply(&world, FaunaCommand::IntroduceFounder {
            x: 8, z: 6, founder, stores: StartingStores::HUNGRY, heading_rad: 0.0,
        }));
        let id = fauna.view().animals[0].id;
        let offset = fauna.config().manifest(founder).modules.iter().find(|m| m.name == module).unwrap().offset;
        cubarium_voxel_sim::habitat::reinstall_heuristics(&mut fauna);
        let config = SimConfig { threads, overlap: true, water_every: 1 };
        let mut kept = Sim::ambient(world, flora, fauna, config);
        assert!(kept.fauna_mut().set_controller(id, Box::new(CueReader(offset))));
        for _ in 0..at {
            kept.step();
        }
        kept.with_layers_mut(|world, flora, _| match founder {
            Founder::Blind => assert!(flora.deposit(site, Deposit { kind: DepositKind::Litter, organic: 1.0, mineral: 0.01, energy: 2.0 })),
            Founder::Capgnawer => {
                let wood = flora.config().species(Species::Glowcap).wood_max;
                assert!(flora.apply(world, Command::Seed { x: 8, z: 6, species: Species::Glowcap, wood }));
            }
            Founder::RippleSnail => {
                world.apply(WorldCommand::AddWater { x: 8, y: TOP + 1, z: 6, volume_m3: world.config().voxel_volume() });
                assert!(flora.seed_film(world) > 0);
                world.apply(WorldCommand::RemoveWater { x: 8, y: TOP + 1, z: 6, volume_m3: world.config().voxel_volume() });
                assert!(flora.view().edible_film_at(site) > 0.0);
            }
            _ => unreachable!(),
        });
        let b = bytes(&kept);
        let (w, f, a) = saved::decode(&b.0, &b.1, &b.2, &[]).unwrap();
        let mut loaded = Sim::ambient(w, f, a, config);
        assert!(loaded.fauna_mut().set_controller(id, Box::new(CueReader(offset))));
        assert!(bytes(&loaded) == b, "{module} checkpoint before the first step");
        kept.fauna_mut().start_tap();
        loaded.fauna_mut().start_tap();
        // 61 ticks: the new source is read at the field's next source scan, at most 40 ticks away
        // (fauna.cue.field_period_s), and then has to diffuse to the reader.
        for t in at + 1..=at + 61 {
            kept.step();
            loaded.step();
            let want = bytes(&kept);
            assert!(bytes(&loaded) == want, "{module} bytes differ at tick {t} after save at {at}, {threads} threads");
            assert_eq!(kept.fauna().tap().unwrap().stream(id), loaded.fauna().tap().unwrap().stream(id), "{module} sample at {t}");
            if threads == 1 {
                serial.push(want);
            } else {
                assert!(serial[t - at - 1] == want, "{module} differs across threads at {t}");
            }
        }
        let reads = kept.fauna().tap().unwrap().stream(id).expect("the controller sampled");
        assert!(reads.iter().any(|s| s.observation[offset] > 0.0), "{module} reached the receptor");
    }
}

/// A reader across the write, with a flowering wall and a flying forager.
fn check_render_share_saves(threads: usize) {
    use cubarium_voxel_flora::{Face, FaceDir, SpurPhase, VineSeed};
    cubarium_voxel_sim::prepare_compute_pool(threads);
    let mut world = flat_world(16);
    world.apply(WorldCommand::SetMaterial { x: 8, y: TOP + 1, z: 4, material: Material::Rock });
    let mut flora = Flora::new(FloraConfig { voxel_m: V, step_every: 4, plant_slices: 4, ..FloraConfig::default() });
    let root = Site { x: 8, y: TOP, z: 5 };
    let face = Face::new(8, TOP + 1, 4, FaceDir::PosZ);
    flora.seed_vine(&world, VineSeed { root, first: face, reserve: 1.0, lineage: None }).unwrap();
    assert!(flora.set_spur(face, SpurPhase::Flower, flora.config().latticevine.nectar_per_flower()));
    let mut fauna = Fauna::new(FaunaConfig::default());
    assert!(fauna.apply(&world, FaunaCommand::IntroduceFounder {
        x: 6, z: 5, founder: Founder::Bellwing, stores: StartingStores::FULL, heading_rad: 0.0,
    }));
    let start = (world.save(), cubarium_voxel_flora::snapshot::encode(&flora), fauna.save());
    let load = |b: &Bytes| {
        let (w, f, a) = saved::decode(&b.0, &b.1, &b.2, &[]).unwrap();
        Sim::new(w, f, a, SimConfig::with_threads(threads), None)
    };
    let (mut lone, mut held) = (load(&start), load(&start));
    let mut publication = cubarium_voxel_flora::RenderCover::default();
    for tick in 1..=12 {
        let reader = (publication.read(held.flora()), held.flora().shared_burrs(), held.fauna().render_inputs());
        lone.step();
        held.step();
        drop(reader);
        let want = bytes(&lone);
        let got = bytes(&held);
        for (name, a, b) in [("world", &want.0, &got.0), ("plants", &want.1, &got.1), ("animals", &want.2, &got.2)] {
            assert!(a == b, "{threads} threads, tick {tick}, {name}");
        }
        if tick == 6 {
            held = load(&got);
        }
    }
}

#[test]
fn load_equal_detritus_reader() { cue_load(Founder::Blind, "Chem(detritus)", 4); }

#[test]
fn load_equal_fungal_reader() { cue_load(Founder::Capgnawer, "Chem(fungal)", 9); }

#[test]
fn load_equal_film_reader() { cue_load(Founder::RippleSnail, "Chem(film)", 4); }

#[test]
fn held_render_saves_1_thread() {
    check_render_share_saves(1);
}

#[test]
fn held_render_saves_2_threads() {
    check_render_share_saves(2);
}

#[test]
fn held_render_saves_8_threads() {
    check_render_share_saves(8);
}
