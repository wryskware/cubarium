//! **SMALLS live config (independent pass), through the full `Sim` tick.** The requirement: a
//! configuration value changed on a running world makes everything the animals sense, from the
//! next update on, what it would be in a world that had that value all along. The oracle is
//! the same world saved at the change and read back under the new config (`saved::decode`, the
//! app's load path, which builds the senses and the beacons from the loaded config): stepped
//! beside the changed world, the three layers' bytes (the senses travel in the animal save's
//! trailer) and the animals' sampled observations (the action tap) agree after every tick.
//!
//! - Every field of [`CueConfig`], enumerated from the struct through serde (a knob added later
//!   joins the table by itself), changed alone mid-run, `field_period_s` included, compared for
//!   three default source periods (120 ticks), on the live schedule at one thread and at three
//!   with the overlapped tick, and on the static schedule (the split tick's `SenseField`).
//! - `scent.nectar_full` with nectar-feeding flyers and a vine in flower, on the same schedules:
//!   the static schedule never steps the plants, so every read after the change is in the plant
//!   tick of the change; at three threads the flyers decide on the frozen view.
//!
//! Each change is checked non-vacuous: what the animals sense (the senses' levels without their
//! config copy, and the tap) differs from a control run that kept the old value. The control is
//! also the oracle's own check: unchanged, the reloaded twin must step as the world.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_fauna::{Command as FaunaCommand, CueConfig, Fauna, FaunaConfig, Founder, Senses, StartingStores};
use cubarium_voxel_flora::{Deposit, DepositKind, Face, FaceDir, Flora, FloraConfig, Site, SpurPhase, VineSeed};
use cubarium_voxel_sim::{saved, ScheduleMode, Sim, SimConfig};

const V: f64 = 0.25;
const DEPTH: u32 = 12;
const TOP: u32 = 2;
/// Ticks the run is stepped before the save every case starts from.
const PRELUDE: usize = 20;
/// Ticks a case's world runs after loading, before the change (its caches built under the old config).
const WARM: usize = 3;

type Bytes = (Vec<u8>, Vec<u8>, Vec<u8>);

fn bytes(sim: &Sim) -> Bytes {
    (sim.world().save(), cubarium_voxel_flora::snapshot::encode(sim.flora()), sim.fauna().save())
}

#[derive(Clone, Copy, Debug)]
struct Setup {
    threads: usize,
    mode: ScheduleMode,
}

impl Setup {
    fn config(self) -> SimConfig {
        SimConfig { threads: self.threads, overlap: self.threads > 1, water_every: 1 }
    }

    /// A sim on `world`, `flora`, `fauna` with live senses (restored from the animal save's
    /// trailer when it carries them, else settled), on this schedule.
    fn sim(self, world: World, flora: Flora, fauna: Fauna) -> Sim {
        cubarium_voxel_sim::prepare_compute_pool(self.threads);
        match self.mode {
            ScheduleMode::Live => Sim::ambient(world, flora, fauna, self.config()),
            mode => {
                let mut senses = Senses::with_cue(fauna.config().cue);
                senses.settle(&world.view(), &flora.view());
                let mut sim = Sim::new(world, flora, fauna, self.config(), Some(senses));
                sim.set_mode(mode);
                sim
            }
        }
    }

    /// The save read back as the app reads it, under the config it carries.
    fn load(self, b: &Bytes) -> Sim {
        let (w, f, a) = saved::decode(&b.0, &b.1, &b.2, &[]).expect("the save reads");
        self.sim(w, f, a)
    }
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

fn litter(organic: f64) -> Deposit {
    Deposit { kind: DepositKind::Litter, organic, mineral: 0.02 * organic, energy: 2.0 * organic }
}

/// What the animals sense, without any config copy: the senses' levels and held sources (the
/// snapshot less its `cue`), and the action tap (every sampled observation).
fn sensed(sim: &Sim) -> String {
    let mut levels = serde_json::to_value(sim.senses().expect("the sim holds its senses").snapshot()).expect("the senses serialise");
    levels.as_object_mut().expect("the snapshot is a struct").remove("cue");
    format!("{levels}\n{:?}", sim.fauna().tap().expect("the tap runs"))
}

/// One case from the save `start`: the world loaded and run `WARM` ticks, `change` applied to
/// it, its twin read back from its save at that moment, both stepped `after` ticks with the
/// same outside `events`. `Err` names the first tick they part; `Ok` is the world's `sensed`
/// trace.
fn case(
    setup: Setup,
    start: &Bytes,
    change: &dyn Fn(&mut FaunaConfig),
    after: usize,
    events: &dyn Fn(&mut Sim),
) -> Result<Vec<String>, String> {
    let mut sim = setup.load(start);
    for _ in 0..WARM {
        events(&mut sim);
        sim.step();
    }
    change(sim.fauna_mut().config_mut());
    let mut twin = setup.load(&bytes(&sim));
    sim.fauna_mut().start_tap();
    twin.fauna_mut().start_tap();
    let mut trace = Vec::with_capacity(after);
    for t in 1..=after {
        events(&mut sim);
        events(&mut twin);
        sim.step();
        twin.step();
        let (got, want) = (bytes(&sim), bytes(&twin));
        let bad: Vec<&str> = [("world", got.0 == want.0), ("plants", got.1 == want.1), ("animals", got.2 == want.2)]
            .iter()
            .filter(|x| !x.1)
            .map(|x| x.0)
            .collect();
        let s = sensed(&sim);
        if !bad.is_empty() || s != sensed(&twin) {
            return Err(format!("tick {t} after the change: {bad:?} bytes differ, senses/tap equal: {}", s == sensed(&twin)));
        }
        trace.push(s);
    }
    Ok(trace)
}

/// `cue` with its field `key` moved: a number halved (an integer doubled and one added, a
/// switch flipped), through serde so that every field the struct has can be named.
fn moved(cue: CueConfig, key: &str) -> CueConfig {
    let mut v = serde_json::to_value(cue).expect("the cue serialises");
    let x = &v[key];
    let new = if let Some(n) = x.as_u64() {
        serde_json::json!(n * 2 + 1)
    } else if let Some(f) = x.as_f64() {
        serde_json::json!(f * 0.5)
    } else if let Some(b) = x.as_bool() {
        serde_json::json!(!b)
    } else {
        panic!("cue knob {key} is neither a number nor a switch: {x}");
    };
    v[key] = new;
    let out: CueConfig = serde_json::from_value(v).expect("the moved cue reads");
    assert_ne!(out, cue, "fixture: {key} moved");
    out
}

/// A plain with the three cue fields' sources (litter, a glowcap troop, a film), a detritus,
/// a fungal and a film reader on their heuristics, and source changes through the run (litter
/// laid and taken between the fields' scans), so the source period matters.
fn cue_scene() -> (World, Flora, Fauna) {
    let mut world = flat_world(24);
    let mut flora = Flora::new(FloraConfig { film_seed_per_m2: 1.0, film_graze_refuge: 0.0, ..FloraConfig::default() });
    for (x, z, organic) in [(4u32, 3u32, 0.2), (12, 8, 0.03), (20, 10, 0.01), (7, 9, 0.06)] {
        assert!(flora.deposit(Site { x, y: TOP, z }, litter(organic)), "fixture: litter at ({x}, {z})");
    }
    // Keep the fungal source below saturation even with the reference halved.
    let mass = CueConfig::default().emit_reference / 4.0;
    flora.seed_troop(&world, Site { x: 10, y: TOP, z: 6 }, mass, mass).expect("fixture: the glowcap");
    world.apply(WorldCommand::AddWater { x: 16, y: TOP + 1, z: 4, volume_m3: world.config().voxel_volume() });
    assert!(flora.seed_film(&world) > 0, "fixture: a film");
    world.apply(WorldCommand::RemoveWater { x: 16, y: TOP + 1, z: 4, volume_m3: world.config().voxel_volume() });
    let mut fauna = Fauna::new(FaunaConfig::default());
    for (x, z, founder) in [(6i64, 4u32, Founder::Blind), (11, 7, Founder::Capgnawer), (15, 5, Founder::RippleSnail)] {
        assert!(
            fauna.apply(&world, FaunaCommand::IntroduceFounder { x, z, founder, stores: StartingStores::HUNGRY, heading_rad: 0.0 }),
            "fixture: a {founder:?}"
        );
    }
    cubarium_voxel_sim::habitat::reinstall_heuristics(&mut fauna);
    (world, flora, fauna)
}

/// Litter laid and taken at ticks off and on the fields' scans (world ticks, the same in
/// every run of a setup).
fn cue_events(sim: &mut Sim) {
    let t = sim.world().tick();
    sim.with_layers_mut(|_, flora, _| match t {
        30 => assert!(flora.deposit(Site { x: 2, y: TOP, z: 2 }, litter(0.04))),
        41 => {
            flora.take_litter(Site { x: 4, y: TOP, z: 3 }, 1.0);
        }
        57 => assert!(flora.deposit(Site { x: 18, y: TOP, z: 7 }, litter(0.3))),
        74 => {
            flora.take_litter(Site { x: 12, y: TOP, z: 8 }, 0.02);
        }
        96 => assert!(flora.deposit(Site { x: 9, y: TOP, z: 1 }, litter(0.02))),
        _ => {}
    });
}

fn every_cue_knob(setup: Setup) {
    let (world, flora, fauna) = cue_scene();
    let mut run = setup.sim(world, flora, fauna);
    for _ in 0..PRELUDE {
        cue_events(&mut run);
        run.step();
    }
    let start = bytes(&run);
    let keys: Vec<String> = serde_json::to_value(CueConfig::default())
        .expect("the cue serialises")
        .as_object()
        .expect("the cue is a struct")
        .keys()
        .cloned()
        .collect();
    assert!(keys.iter().any(|k| k == "field_period_s"), "fixture: the table holds the source period ({keys:?})");
    let after = 120;
    let control = case(setup, &start, &|_| {}, after, &cue_events)
        .unwrap_or_else(|e| panic!("{setup:?}: the oracle: the world reloaded with no change parts from the world: {e}"));
    let mut fails = Vec::new();
    for key in &keys {
        let change = |c: &mut FaunaConfig| c.cue = moved(c.cue, key);
        match case(setup, &start, &change, after, &cue_events) {
            Err(e) => fails.push(format!("{key}: {e}")),
            Ok(trace) => {
                if trace == control {
                    fails.push(format!("{key}: vacuous: what the animals sense never moved from the unchanged run"));
                }
            }
        }
    }
    assert!(fails.is_empty(), "{setup:?}, {} of {} cue knobs:\n{}", fails.len(), keys.len(), fails.join("\n"));
}

#[test]
fn every_cue_knob_changed_live_steps_as_reloaded_live_1_thread() {
    every_cue_knob(Setup { threads: 1, mode: ScheduleMode::Live });
}

#[test]
fn every_cue_knob_changed_live_steps_as_reloaded_live_3_threads() {
    every_cue_knob(Setup { threads: 3, mode: ScheduleMode::Live });
}

#[test]
fn every_cue_knob_changed_live_steps_as_reloaded_static_3_threads() {
    every_cue_knob(Setup { threads: 3, mode: ScheduleMode::Static });
}

/// A plain with a rock wall under a latticevine in flower and nectar-feeding flyers.
fn nectar_scene() -> (World, Flora, Fauna) {
    let mut world = flat_world(16);
    world.apply(WorldCommand::SetMaterial { x: 8, y: TOP + 1, z: 4, material: Material::Rock });
    let mut flora = Flora::new(FloraConfig { voxel_m: V, step_every: 4, plant_slices: 4, ..FloraConfig::default() });
    let first = Face::new(8, TOP + 1, 4, FaceDir::PosZ);
    flora.seed_vine(&world, VineSeed { root: Site { x: 8, y: TOP, z: 5 }, first, reserve: 1.0, lineage: None }).expect("fixture: the vine");
    let per = flora.config().latticevine.nectar_per_flower();
    assert!(flora.set_spur(first, SpurPhase::Flower, per), "fixture: a flower");
    let mut fauna = Fauna::new(FaunaConfig::default());
    for (x, z) in [(5i64, 4u32), (11, 6), (3, 9)] {
        assert!(fauna.apply(&world, FaunaCommand::IntroduceFounder { x, z, founder: Founder::Bellwing, stores: StartingStores::HUNGRY, heading_rad: 0.0 }));
    }
    cubarium_voxel_sim::habitat::reinstall_heuristics(&mut fauna);
    (world, flora, fauna)
}

fn nectar_full(setup: Setup) {
    let (world, flora, fauna) = nectar_scene();
    let mut run = setup.sim(world, flora, fauna);
    for _ in 0..PRELUDE {
        run.step();
    }
    let start = bytes(&run);
    let after = 60;
    let control = case(setup, &start, &|_| {}, after, &|_| {})
        .unwrap_or_else(|e| panic!("{setup:?}: the oracle: the world reloaded with no change parts from the world: {e}"));
    let change = |c: &mut FaunaConfig| c.scent.nectar_full *= 4.0;
    let trace = case(setup, &start, &change, after, &|_| {}).unwrap_or_else(|e| panic!("{setup:?}: nectar_full: {e}"));
    assert!(trace != control, "{setup:?}: non-vacuous: the new nectar_full moves what the flyers sense");
}

#[test]
fn a_nectar_full_change_steps_as_reloaded_live_1_thread() {
    nectar_full(Setup { threads: 1, mode: ScheduleMode::Live });
}

#[test]
fn a_nectar_full_change_steps_as_reloaded_live_3_threads() {
    nectar_full(Setup { threads: 3, mode: ScheduleMode::Live });
}

#[test]
fn a_nectar_full_change_steps_as_reloaded_static_1_thread() {
    nectar_full(Setup { threads: 1, mode: ScheduleMode::Static });
}

#[test]
fn a_nectar_full_change_steps_as_reloaded_static_3_threads() {
    nectar_full(Setup { threads: 3, mode: ScheduleMode::Static });
}
