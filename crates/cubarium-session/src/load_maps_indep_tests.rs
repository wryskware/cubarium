//! **LOAD-MAPS-TESTS (independent pass), the session's own save and resume.** The loop's
//! asynchronous save copies the layers at its command point and writes them on a writer thread
//! while the world runs on; `prepare_loaded` and `install` resume it. The law (LOAD-EQUAL): the
//! resumed world steps exactly as the world never saved. Here the save is taken while the three
//! cue fields have three different ages and the water map holds facts the world has since
//! changed (the last water drained the tick of the save), and the live world is dug the moment
//! the copy is taken, before the writer is joined: the frozen copy, not the live world, is what
//! must be written. Every expectation is the never-saved twin's bytes.

use super::*;
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Material};
use cubarium_voxel_fauna::{Actions, Command as FaunaCommand, Controller, FaunaConfig, Response, StartingStores};
use cubarium_voxel_flora::{Command as PlantCommand, Deposit, DepositKind, FloraConfig, Site, Species};

const TOP: u32 = 2;
/// The save's tick, chosen for the cue fields' ages there (see `ages` in the test).
const SAVE_AT: u64 = 13;
const AFTER: u64 = 25;

struct Reader(usize);

impl Controller for Reader {
    fn drive(&mut self, o: &[f64]) -> Response {
        Response::Bounded(Actions { turn: o[self.0] + 0.5 * o[self.0 + 1], forward: 0.2 * o[self.0 + 2], feed: 0.0 })
    }

    fn reset(&mut self) {}
}

/// A shredder and a capgnawer on their cue fields' receptors, a ripple-snail on its heuristic
/// (the water map's reader), on a dry soil plain.
const BODIES: [(Founder, Option<&str>, i64, u32); 3] = [
    (Founder::Blind, Some("Chem(detritus)"), 5, 3),
    (Founder::Capgnawer, Some("Chem(fungal)"), 12, 8),
    (Founder::RippleSnail, None, 18, 5),
];

fn prepared() -> Prepared {
    let mut world = World::empty(cubarium_voxel::Config {
        width: 24,
        height: 8,
        depth: 12,
        voxel_m: 0.25,
        rain_m_per_s: 0.0,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..Default::default()
    });
    for x in 0..24 {
        for z in 0..12 {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let flora = Flora::new(FloraConfig { film_seed_per_m2: 1.0, film_graze_refuge: 0.0, ..FloraConfig::default() });
    let mut fauna = Fauna::new(FaunaConfig::default());
    for (k, &(founder, _, x, z)) in BODIES.iter().enumerate() {
        assert!(fauna.apply(&world, FaunaCommand::IntroduceFounder { x, z, founder, stores: StartingStores::HUNGRY, heading_rad: 0.7 * k as f64 }));
    }
    cubarium_voxel_sim::habitat::reinstall_heuristics(&mut fauna);
    Prepared { world, flora, fauna, label: "load maps".into(), exec: SimParams { threads: 1, ..Default::default() } }
}

/// The receptor readers' controllers (not saved: every driver hands them back).
fn drive(sim: &mut Sim) {
    let bodies: Vec<(u64, Founder)> = sim.fauna().view().animals.iter().filter_map(|a| a.founder.map(|f| (a.id, f))).collect();
    for (id, founder) in bodies {
        if let Some(module) = BODIES.iter().find(|b| b.0 == founder).and_then(|b| b.1) {
            let at = sim.fauna().config().manifest(founder).modules.iter().find(|m| m.name == module).unwrap().offset;
            sim.fauna_mut().set_controller(id, Box::new(Reader(at)));
        }
    }
}

fn host() -> (Loop, Session) {
    let options = SessionOptions { feed: false, ..SessionOptions::default() };
    let session = Session::new(options.clone());
    let (out, _reader) = mpsc::channel();
    let host = Loop::new(options, out, session.shared.clone());
    (host, session)
}

fn sim(host: &mut Loop) -> &mut Sim {
    &mut host.run.as_mut().expect("a world runs").sim
}

fn flood(world: &mut World, cells: &[(i64, u32)]) {
    let volume_m3 = world.config().voxel_volume();
    for &(x, z) in cells {
        world.apply(WorldCommand::AddWater { x, y: TOP + 1, z, volume_m3 });
    }
}

/// The world's changes after the step that reached each tick, before that tick's save.
fn events(sim: &mut Sim) {
    match sim.world().tick() {
        4 => assert!(sim.flora_mut().deposit(Site { x: 7, y: TOP, z: 3 }, Deposit { kind: DepositKind::Litter, organic: 1.0, mineral: 0.01, energy: 2.0 })),
        6 => sim.with_layers_mut(|world, flora, _| {
            let wood = flora.config().species(Species::Glowcap).wood_max;
            assert!(flora.apply(world, PlantCommand::Seed { x: 13, z: 8, species: Species::Glowcap, wood }));
        }),
        8 => sim.with_layers_mut(|world, flora, _| {
            flood(world, &[(17, 6), (18, 6), (19, 6), (20, 6), (19, 7)]);
            assert!(flora.seed_film(world) > 0, "fixture: film forms on the wet faces");
        }),
        // The last water gone, the tick of the save.
        13 => {
            let world = sim.world_mut();
            let c = world.config().clone();
            let wet: Vec<usize> = world.view().free.iter().enumerate().filter(|&(_, &v)| v > 0.0).map(|(i, _)| i).collect();
            for i in wet {
                let (x, y, z) = c.coords(i);
                world.apply(WorldCommand::RemoveWater { x: i64::from(x), y, z, volume_m3: 4.0 * c.voxel_volume() });
            }
        }
        20 => sim.with_layers_mut(|world, _, _| flood(world, &[(17, 6), (6, 9)])),
        _ => {}
    }
}

fn bytes(sim: &Sim) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    (sim.world().save(), cubarium_voxel_flora::snapshot::encode(sim.flora()), sim.fauna().save())
}

/// **An asynchronous session save, taken while the detritus, fungal and film fields are three
/// different ages from their last updates and the water map holds water the world no longer has,
/// with the live world dug right after the copy and before the write, resumes through the
/// store and `install` as the world never saved**, its three layers equal to the twin's at every
/// one of the 25 ticks after.
#[test]
fn load_maps_session_save_with_three_cue_ages_and_a_dig_after_the_copy_resumes_as_never_saved() {
    // The fields' ages at the save (fauna tick = world tick here): one field a tick, each once a
    // period (`fauna.cue.field_period_s`), on `cadence::fauna_field_phases` (detritus, fungal, film).
    let every = cubarium_voxel_fauna::field_period_ticks(&cubarium_voxel_fauna::CueConfig::default());
    let ages: Vec<u64> = cubarium_voxel::cadence::fauna_field_phases(every)[..3]
        .iter()
        .map(|&p| (SAVE_AT + every - p % every) % every)
        .collect();
    assert!(ages[0] != ages[1] && ages[1] != ages[2] && ages[0] != ages[2], "fixture: three cue ages at the save ({ages:?})");

    let dir = std::env::temp_dir().join(format!("cubarium-load-maps-indep-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (mut live, _s1) = host();
    live.install(prepared(), 0);
    drive(sim(&mut live));
    while sim(&mut live).world().tick() < SAVE_AT {
        sim(&mut live).step();
        events(sim(&mut live));
    }
    let (reply, saved) = mpsc::channel();
    live.save(dir.clone(), Some(reply), false);
    // The world goes on the instant the copy is taken: a dig moves its passage geometry.
    sim(&mut live).world_mut().apply(WorldCommand::SetMaterial { x: 9, y: TOP, z: 11, material: Material::Air });
    live.writer.take().expect("the save reached its command point").join().unwrap();
    let meta = saved.try_recv().expect("the writer replied").expect("the save wrote");
    assert_eq!(meta.tick, SAVE_AT);

    let loaded = prepare_loaded(&SimParams { threads: 1, ..Default::default() }, &dir).expect("the save loads");
    std::fs::remove_dir_all(&dir).unwrap();
    let (mut resumed, _s2) = host();
    resumed.install(loaded, 0);
    drive(sim(&mut resumed));

    let (mut twin, _s3) = host();
    twin.install(prepared(), 0);
    drive(sim(&mut twin));
    while sim(&mut twin).world().tick() < SAVE_AT {
        sim(&mut twin).step();
        events(sim(&mut twin));
    }
    assert!(bytes(sim(&mut resumed)) == bytes(sim(&mut twin)), "the resumed world is the twin at the save, before a step");
    for _ in 0..AFTER {
        for s in [&mut resumed, &mut twin] {
            sim(s).step();
            events(sim(s));
        }
        let (got, want) = (bytes(sim(&mut resumed)), bytes(sim(&mut twin)));
        let t = sim(&mut twin).world().tick();
        assert!(got.0 == want.0, "the world differs at tick {t}");
        assert!(got.1 == want.1, "the plants differ at tick {t}");
        assert!(got.2 == want.2, "the animals differ at tick {t}");
    }
}

fn generated_checkpoints(threads: usize) {
    cubarium_voxel_sim::prepare_compute_pool(threads);
    for seed in [17, 38, 73] {
        let mut rng = cubarium_voxel::KeyedRng::from_state(seed);
        let mut p = prepared();
        p.exec.threads = threads;
        p.exec.water_every = 1 + rng.below(3) as u32;
        p.world.set_spring_cell(Some((9, TOP + 1, 7)));
        for _ in 0..24 {
            let (x, z) = (rng.below(24) as i64, rng.below(12) as u32);
            if rng.below(3) == 0 {
                p.world.apply(WorldCommand::SetMaterial { x, y: TOP + 1, z, material: Material::Rock });
            } else {
                p.world.apply(WorldCommand::AddWater { x, y: TOP + 1, z, volume_m3: rng.unit() * 0.02 });
            }
        }
        p.world.apply(WorldCommand::RainPulse { volume_m3: rng.unit() });
        let wood = p.flora.config().species(Species::Glowcap).wood_max;
        p.flora.apply(&p.world, PlantCommand::Seed { x: 4, z: 4, species: Species::Glowcap, wood });
        let exec = p.exec;
        let mut live = crate::create::ready_sim(p.world, p.flora, p.fauna, exec.sim_config());
        let checkpoint = 1 + rng.below(19);
        for _ in 0..checkpoint { live.step(); }
        let edits = if seed == 73 { cubarium_voxel::edit_log::TERRAIN_LOG_CAP + 1 } else { 1 };
        for edit in 0..edits {
            let material = if edit % 2 == 0 { Material::Air } else { Material::Soil };
            live.world_mut().apply(WorldCommand::SetMaterial { x: 15, y: TOP, z: 10, material });
        }
        let dir = std::env::temp_dir().join(format!("generated-save-law-{}-{threads}-{seed}", std::process::id()));
        store::save_whole(&dir, live.world(), live.flora(), &live.fauna().clone_for_save()).unwrap();
        let p = crate::prepare_loaded(&exec, &dir).unwrap();
        let mut back = crate::create::ready_sim(p.world, p.flora, p.fauna, p.exec.sim_config());
        std::fs::remove_dir_all(dir).unwrap();
        for after in 0..=12 {
            let context = format!("{threads} threads, seed {seed}, {checkpoint}+{after}");
            let (w, f, a) = bytes(&live);
            let (ww, ff, aa) = bytes(&back);
            assert!(w == ww, "world at {context}");
            assert!(f == ff, "flora at {context}");
            assert!(a == aa, "fauna and colony at {context}");
            live.step();
            back.step();
        }
    }
}

#[test]
fn generated_checkpoints_at_1_thread() {
    generated_checkpoints(1);
}

#[test]
fn generated_checkpoints_at_2_threads() {
    generated_checkpoints(2);
}

#[test]
fn generated_checkpoints_at_8_threads() {
    generated_checkpoints(8);
}
