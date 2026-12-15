//! **The wild drinkers' fields warm on every way the live tick runs** (independent pass on the
//! in-place warm-up: the warm-up moved from the overlapped tick's `Begin` into the plant and
//! animal leg, beside the plants' start, on the in-place paths only).
//!
//! The four live paths (`Sim::step`):
//! 1. chained (`overlap = false`);
//! 2. overlapped, copied (CPU water, more than one thread): a `LaggedWorld` read copy exists;
//! 3. overlapped, in place, one thread;
//! 4. overlapped, in place, several threads, forced with CPU water by
//!    `cubarium_voxel_sim::set_overlap_in_place(true)`.
//!
//! What is protected: on each path a grazing lineage that needs water gets a drinking field
//! whose sources are the world's water, and a thirsty grazer drinks (R1); the in-place tick
//! gives the same animals, water and field at one thread and at several (R2, the write
//! discipline: results never depend on the thread count); the in-place and copied ticks give
//! the same field, animals and water, tick for tick, both reading the tick-start water (R3).
//!
//! **Process-global state.** `set_overlap_in_place` is process-wide, and so is the compute pool
//! (the first `Sim` with `threads > 1` in a process sizes it). nextest gives every test its
//! own process; plain `cargo test` runs them all in one, where a test that switches the
//! in-place tick on would take the copied tick away from another test running beside it. So
//! every test here opens with [`in_place`], which sets the switch the test needs and holds a
//! turn until the test ends: the tests of this file run one at a time when they share a
//! process, and the switch is off again after each. A comparison of two thread counts runs
//! both sims in one test: the one-thread sim builds no pool and runs every phase on the
//! calling thread (`Sim::new`), so it is an independent reference beside the several-thread
//! sim.
//!
//! The world: rock floor, one rock pit holding still water (rock walls keep it in place under
//! the live water), optionally a puddle on the open floor that spreads, so the sources move.
//! CPU water is named explicitly so no first tick tries a card.

use cubarium_voxel::{Command as Edit, Config, Material, WaterBackend, World, weather::DayClock};
use cubarium_voxel_fauna::{
    Activity, Animal, Command, Fauna, FaunaConfig, Founder, StartingStores, heuristic, maps::drinking::DrinkRoute,
};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::{LaggedWorld, Sim, SimConfig, Site, set_overlap_in_place};

const V: f64 = 0.25;
const Z: u32 = 10;
const GRAZER: Founder = Founder::Browser;
/// The still pond: a pit dug into the rock floor, one cell.
const PIT: [u32; 3] = [10, 1, Z];
/// The spreading puddle, poured on the open floor.
const PUDDLE: [u32; 3] = [22, 2, Z];
/// Ticks: enough for a small-budget build and a grazer walking four cells to the bank.
const BOUND: usize = 240;
const THREADS: usize = 4;

/// One test's turn with the process-wide in-place switch: set on taking it, off again when
/// the test ends (passed or failed), and only then free for the next test.
struct Turn {
    _held: std::sync::MutexGuard<'static, ()>,
}

fn in_place(on: bool) -> Turn {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    // A test that failed while it held the turn leaves nothing behind but the switch, which
    // its `Turn` put back; the next test may go on.
    let held = TURN.lock().unwrap_or_else(|failed| failed.into_inner());
    set_overlap_in_place(on);
    Turn { _held: held }
}

impl Drop for Turn {
    fn drop(&mut self) {
        // Runs before `_held` is released, so no other test of this file sees the switch on.
        set_overlap_in_place(false);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Water {
    /// The pit alone: nothing moves the water but a drink.
    Still,
    /// The pit and a puddle on the open floor that spreads (and thins below drinking depth).
    Spreading,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Path {
    Chained,
    Copied,
    InPlaceOne,
    InPlaceMany,
}

impl Path {
    fn config(self) -> SimConfig {
        let (threads, overlap) = match self {
            Path::Chained => (1, false),
            Path::Copied | Path::InPlaceMany => (THREADS, true),
            Path::InPlaceOne => (1, true),
        };
        SimConfig { threads, overlap, water_every: 1 }
    }
}

/// A living world with two thirsty grazers several cells from the pit.
fn world_with_grazers(path: Path, water: Water) -> (Sim, [u64; 2]) {
    let mut world = World::empty(Config {
        width: 32, depth: 24, height: 20, voxel_m: V, water_backend: WaterBackend::Cpu,
        day: DayClock { start_hour: 12.0, ..Default::default() }, ..Default::default()
    });
    assert_eq!((world.config().rain_m_per_s, world.config().evaporation_m_per_s), (0.0, 0.0), "fixture: no weather moves the water");
    for z in 0..24 {
        for x in 0..32 {
            world.apply(Edit::SetMaterial { x, y: 1, z, material: Material::Rock });
        }
    }
    world.apply(Edit::SetMaterial { x: PIT[0].into(), y: PIT[1], z: PIT[2], material: Material::Air });
    pour(&mut world, PIT, 0.01);
    if water == Water::Spreading {
        pour(&mut world, PUDDLE, 0.01);
    }

    let mut cfg = FaunaConfig::default();
    cfg.wild_thirst.on = true;
    // A small explicit budget in place of the tuned default, so a pass can carry from tick
    // to tick on whichever path runs.
    cfg.maps.drink_work_per_tick = 256;
    cfg.founders[GRAZER.index()].active = Activity::Diurnal;
    assert!(cfg.founder(GRAZER).water_need_m3_per_day > 0.0, "fixture: the grazer's lineage needs water");
    let mut fauna = Fauna::new(cfg);
    fauna.set_births_enabled(false);
    let mut sim = Sim::with_live_senses(world, Flora::new(FloraConfig::default()), fauna, path.config());
    let ids = [(6, Z), (6, Z + 2)].map(|(x, z)| {
        let id = sim.with_layers_mut(|w, _, fa| {
            assert!(fa.apply(w, Command::IntroduceFounder {
                x: i64::from(x), z, founder: GRAZER, stores: StartingStores::FULL, heading_rad: std::f64::consts::FRAC_PI_2,
            }));
            let id = fa.animals().last().unwrap().id;
            assert!(fa.set_controller(id, heuristic(GRAZER, fa.config().teachers)));
            id
        });
        make_thirsty(&mut sim, id);
        id
    });
    (sim, ids)
}

fn pour(world: &mut World, [x, y, z]: [u32; 3], m3: f64) {
    let added = world.apply(Edit::AddWater { x: x.into(), y, z, volume_m3: m3 });
    assert!((added - m3).abs() < 1e-12, "fixture: the cell took {added} of {m3}");
}

/// Thirsty enough to go and drink, not yet weak: halfway from `seek_days` to `weak_days`.
fn make_thirsty(sim: &mut Sim, id: u64) {
    let k = sim.fauna().config().wild_thirst;
    assert!(k.seek_days < k.weak_days && k.weak_days < k.lethal_days, "fixture: thresholds in order");
    let days = 0.5 * (k.seek_days + k.weak_days);
    let need = cubarium_voxel_fauna::wild_thirst::body_need_m3_per_day(sim.fauna().config(), &animal(sim, id));
    assert!(need > 0.0, "fixture: this body carries a thirst");
    sim.fauna_mut().body_mut(id).thirst_m3 = days * need;
}

fn animal(sim: &Sim, id: u64) -> Animal {
    *sim.fauna().view().animal(id).expect("alive")
}

fn drunk(sim: &Sim) -> f64 {
    sim.fauna().view().ledger.thirst.drunk_m3[GRAZER.index()]
}

/// What a reader of the grazers' field can see: every face's distance, and each source face
/// (distance 0) with the cell it drinks from.
#[derive(Debug, PartialEq)]
struct FieldShot {
    distances: Vec<(Site, Option<u32>)>,
    sources: Vec<(Site, [u32; 3])>,
}

fn field_shot(sim: &Sim) -> Option<FieldShot> {
    let field = sim.fauna().drinking_field(GRAZER)?;
    let faces = &field.graph().faces;
    let distances = faces.iter().map(|&f| (f, field.distance(f))).collect();
    let sources = faces.iter().filter(|&&f| field.distance(f) == Some(0)).map(|&f| match field.route(f) {
        Some(DrinkRoute::Drink { cell }) => (f, cell),
        other => panic!("a source face {f:?} routes {other:?}, not a drink"),
    }).collect();
    Some(FieldShot { distances, sources })
}

/// Which path the last tick took, read from the sim: only the copied path keeps a read copy.
fn assert_on_path(sim: &mut Sim, path: Path) {
    let copied = sim.ecs().contains_resource::<LaggedWorld>();
    assert_eq!(copied, path == Path::Copied, "fixture: {path:?} reached (read copy present: {copied})");
    assert_eq!(sim.config().overlap, path != Path::Chained);
}

// ------------------------------------------------------------------------ R1: each path

/// On `path`: the grazers' field appears with the pit as its only source, and a thirsty
/// grazer drinks (its thirst falls across a tick and the ledger books a wild drink), within
/// `BOUND` ticks. A path that never warms the field leaves the grazers with no route to water.
fn grazers_find_and_drink_on(path: Path) {
    let (mut sim, ids) = world_with_grazers(path, Water::Still);
    let mut field_seen = false;
    let mut drank = false;
    for tick in 0..BOUND {
        let before = ids.map(|id| animal(&sim, id).thirst_m3);
        sim.step();
        if tick == 0 {
            assert_on_path(&mut sim, path);
        }
        if let Some(shot) = field_shot(&sim) {
            for (face, cell) in &shot.sources {
                assert_eq!(*cell, PIT, "{path:?} tick {tick}: source {face:?} drinks from a cell holding no water");
            }
            field_seen |= !shot.sources.is_empty();
        }
        let fell = ids.iter().zip(before).any(|(&id, b)| animal(&sim, id).thirst_m3 < b);
        if fell && drunk(&sim) > 0.0 {
            drank = true;
            break;
        }
    }
    assert!(field_seen, "{path:?}: no drinking field with a source within {BOUND} ticks");
    assert!(drank, "{path:?}: no thirsty grazer drank within {BOUND} ticks");
    assert!(field_seen && sim.fauna().drinking_field(GRAZER).is_some(), "{path:?}: the field stays while drinkers live");
}

#[test]
fn chained_tick_warms_the_drinkers_field() {
    let _turn = in_place(false);
    grazers_find_and_drink_on(Path::Chained);
}

#[test]
fn copied_overlap_warms_the_drinkers_field() {
    let _turn = in_place(false);
    grazers_find_and_drink_on(Path::Copied);
}

#[test]
fn in_place_one_thread_warms_the_drinkers_field() {
    let _turn = in_place(false);
    grazers_find_and_drink_on(Path::InPlaceOne);
}

#[test]
fn in_place_several_threads_warms_the_drinkers_field() {
    let _turn = in_place(true);
    grazers_find_and_drink_on(Path::InPlaceMany);
}

// ---------------------------------------------------------- R2, R3: tick-for-tick equality

/// Step `a` and `b` together for `BOUND` ticks and require the same world, animals and
/// field after every tick. Returns whether anyone drank and how many distinct source sets
/// the field showed, so a caller can tell the comparison was not vacuous.
fn lockstep(a: &mut Sim, b: &mut Sim, what: &str) -> (bool, usize) {
    let mut source_sets: Vec<Vec<(Site, [u32; 3])>> = Vec::new();
    for tick in 0..BOUND {
        a.step();
        b.step();
        let (fa, fb) = (field_shot(a), field_shot(b));
        assert_eq!(fa, fb, "{what}: the drinking fields differ after tick {tick}");
        assert_eq!(
            format!("{:?}", a.fauna().view().animals), format!("{:?}", b.fauna().view().animals),
            "{what}: the animals differ after tick {tick}"
        );
        assert_eq!(a.fauna().view().ledger, b.fauna().view().ledger, "{what}: the animal ledgers differ after tick {tick}");
        // The whole world, water included: the warm-up writes nothing to it on any path.
        assert!(a.world() == b.world(), "{what}: the worlds differ after tick {tick}");
        if let Some(shot) = fa
            && source_sets.last() != Some(&shot.sources)
        {
            source_sets.push(shot.sources);
        }
    }
    (drunk(a) > 0.0, source_sets.len())
}

/// **R2.** In place at one thread (path 3) and at several (path 4) the same world ends the
/// same, tick for tick, while the field is built, drunk from and repaired as a puddle spreads.
#[test]
fn in_place_tick_is_the_same_at_one_and_several_threads() {
    let _turn = in_place(true);
    let (mut one, _) = world_with_grazers(Path::InPlaceOne, Water::Spreading);
    let (mut many, _) = world_with_grazers(Path::InPlaceMany, Water::Spreading);
    let (drank, sets) = lockstep(&mut one, &mut many, "in place, 1 vs 4 threads");
    assert_on_path(&mut one, Path::InPlaceOne);
    assert_on_path(&mut many, Path::InPlaceMany);
    assert!(drank, "fixture: a grazer drank, so the comparison covers drinking");
    assert!(sets > 1, "fixture: the field's sources changed as the puddle spread ({sets} source sets)");
}

/// **R3, still water.** The copied overlap (path 2) and the in-place tick (path 3) show the
/// same drinking field after the same ticks.
#[test]
fn in_place_and_copied_show_the_same_field_on_still_water() {
    let _turn = in_place(false);
    let (mut copied, _) = world_with_grazers(Path::Copied, Water::Still);
    let (mut in_place, _) = world_with_grazers(Path::InPlaceOne, Water::Still);
    let (drank, _) = lockstep(&mut copied, &mut in_place, "copied vs in place, still water");
    assert_on_path(&mut copied, Path::Copied);
    assert_on_path(&mut in_place, Path::InPlaceOne);
    assert!(drank, "fixture: a grazer drank, so the comparison covers drinking");
}

/// **R3 on moving water.** Both paths read the water as it stood at the tick's start, so the
/// field agrees even while a puddle spreads: a warm-up that read the water after this tick's
/// water leg would show the next tick's sources early.
#[test]
fn in_place_and_copied_show_the_same_field_on_spreading_water() {
    let _turn = in_place(false);
    let (mut copied, _) = world_with_grazers(Path::Copied, Water::Spreading);
    let (mut in_place, _) = world_with_grazers(Path::InPlaceOne, Water::Spreading);
    let (_, sets) = lockstep(&mut copied, &mut in_place, "copied vs in place, spreading water");
    assert_on_path(&mut copied, Path::Copied);
    assert_on_path(&mut in_place, Path::InPlaceOne);
    assert!(sets > 1, "fixture: the field's sources changed as the puddle spread ({sets} source sets)");
}
