//! **LOAD-MAPS-TESTS (independent pass): the animals' water map and the three ambient cue fields
//! survive a save and a load.** The law (LOAD-EQUAL): a world saved and loaded mid-run steps
//! exactly as the world never saved, its three saved layers equal byte for byte at every later
//! tick, at 1, 2 and 8 threads. SCHEDULE made the water map re-read in runs across its period
//! and the detritus, fungal and film fields update on their own phase ticks, so a running world
//! holds facts up to a period old; LOAD-MAPS saves them.
//!
//! Every expectation here is the never-saved twin's own bytes (or its own readings, through the
//! readers' held actions, which the animal save carries); the loaded run's output is never the
//! oracle. The fixtures' own claims (the map held or dropped, warms skipped, fields stale or
//! empty) are read off the twin through the layer's document and the senses' snapshot, so the
//! coverage is shown rather than hoped for.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World};
use cubarium_voxel_fauna::{Actions, Command as FaunaCommand, Controller, Fauna, FaunaConfig, Founder, Response, StartingStores};
use cubarium_voxel_flora::{Command as PlantCommand, Deposit, DepositKind, Flora, FloraConfig, Site, Species};
use cubarium_voxel_sim::{saved, Sim, SimConfig};

const V: f64 = 0.25;
const W: u32 = 24;
const D: u32 = 12;
const TOP: u32 = 2;
/// The last tick saved and loaded: two whole water-map periods (20 ticks at the one-second cap)
/// and four of the cue fields' (10 ticks), with every event inside them.
const LAST: usize = 45;
/// Ticks each load is stepped beside the twin: past every field's next phase and a whole
/// water-map period, so every run owed at the save comes due.
const AFTER: usize = 25;
/// A load of the load, this many ticks into each loaded run.
const RELOAD_AT: usize = 7;

type Bytes = (Vec<u8>, Vec<u8>, Vec<u8>);

fn bytes(sim: &Sim) -> Bytes {
    (sim.world().save(), cubarium_voxel_flora::snapshot::encode(sim.flora()), sim.fauna().save())
}

fn flat(topology: Topology) -> World {
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: 8,
        depth: D,
        voxel_m: V,
        topology,
        rain_m_per_s: 0.0,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..W {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// A controller whose every action is one of its chemical receptor's three channels (the
/// response, its trend, its validity), so the held action the animal save carries changes with
/// any difference in what the receptor read.
struct Reader(usize);

impl Controller for Reader {
    fn drive(&mut self, o: &[f64]) -> Response {
        Response::Bounded(Actions { turn: o[self.0] + 0.5 * o[self.0 + 1], forward: 0.2 * o[self.0 + 2], feed: 0.0 })
    }

    fn reset(&mut self) {}
}

/// The readers: a shredder on the detritus field, a capgnawer on the fungal field, a
/// ripple-snail on the film field (the water map's only reader until it is taken off at `SNAIL_GOES`).
const READERS: [(Founder, &str, i64, u32); 3] = [
    (Founder::Blind, "Chem(detritus)", 5, 3),
    (Founder::Capgnawer, "Chem(fungal)", 12, 8),
    (Founder::RippleSnail, "Chem(film)", 18, 5),
];

fn offset(fauna: &Fauna, founder: Founder, module: &str) -> usize {
    fauna.config().manifest(founder).modules.iter().find(|m| m.name == module).expect("the receptor module").offset
}

/// The tick the film reader is taken off (its id may be handed to a later body).
const SNAIL_GOES: u64 = 21;

/// Hand each reader still standing its receptor-driven controller (controllers are not saved).
fn drive_readers(sim: &mut Sim, ids: &[u64; 3]) {
    for (k, &(founder, module, ..)) in READERS.iter().enumerate() {
        if founder == Founder::RippleSnail && sim.world().tick() >= SNAIL_GOES {
            continue;
        }
        let at = offset(sim.fauna(), founder, module);
        sim.fauna_mut().set_controller(ids[k], Box::new(Reader(at)));
    }
}

/// The founding: the three readers on a dry soil plain, nothing yet in any field.
fn founded(topology: Topology, threads: usize) -> (Sim, [u64; 3]) {
    let world = flat(topology);
    let flora = Flora::new(FloraConfig { film_seed_per_m2: 1.0, film_graze_refuge: 0.0, ..FloraConfig::default() });
    let mut fauna = Fauna::new(FaunaConfig::default());
    let mut ids = [0; 3];
    for (k, &(founder, _, x, z)) in READERS.iter().enumerate() {
        assert!(fauna.apply(&world, FaunaCommand::IntroduceFounder { x, z, founder, stores: StartingStores::HUNGRY, heading_rad: 0.7 * k as f64 }));
        ids[k] = fauna.view().animals.iter().map(|a| a.id).max().unwrap();
    }
    cubarium_voxel_sim::habitat::reinstall_heuristics(&mut fauna);
    let mut sim = Sim::ambient(world, flora, fauna, SimConfig { threads, overlap: true, water_every: 1 });
    drive_readers(&mut sim, &ids);
    (sim, ids)
}

fn flood(world: &mut World, cells: &[(i64, u32)]) {
    let volume_m3 = world.config().voxel_volume();
    for &(x, z) in cells {
        world.apply(WorldCommand::AddWater { x, y: TOP + 1, z, volume_m3 });
    }
}

/// Take every cell's free water off the world: the last water gone.
fn drain(world: &mut World) {
    let c = world.config().clone();
    let wet: Vec<usize> = world.view().free.iter().enumerate().filter(|&(_, &v)| v > 0.0).map(|(i, _)| i).collect();
    for i in wet {
        let (x, y, z) = c.coords(i);
        world.apply(WorldCommand::RemoveWater { x: i64::from(x), y, z, volume_m3: 4.0 * c.voxel_volume() });
    }
    assert!(world.view().free.iter().all(|&v| v <= 0.0), "fixture: the drain leaves no free water");
}

fn set(world: &mut World, x: i64, z: u32, material: Material) {
    world.apply(WorldCommand::SetMaterial { x, y: TOP, z, material });
}

/// The world's changes, applied after the step that reached tick `t` and before that tick's
/// save (so a save can hold an edit no warm has seen yet). Both histories replay the ones after
/// the tick a load starts at.
fn events(sim: &mut Sim, snail: u64) {
    let t = sim.world().tick();
    match t {
        // Litter falls by the shredder (it rots from here on).
        4 => assert!(sim.flora_mut().deposit(Site { x: 7, y: TOP, z: 3 }, Deposit { kind: DepositKind::Litter, organic: 1.0, mineral: 0.01, energy: 2.0 })),
        // A fungal source by the capgnawer.
        6 => sim.with_layers_mut(|world, flora, _| {
            let wood = flora.config().species(Species::Glowcap).wood_max;
            assert!(flora.apply(world, PlantCommand::Seed { x: 13, z: 8, species: Species::Glowcap, wood }), "fixture: a glowcap stands");
        }),
        // A flood beside the snail on a map that held no water, and film seeded on the faces
        // it wets.
        8 => sim.with_layers_mut(|world, flora, _| {
            flood(world, &[(17, 6), (18, 6), (19, 6), (20, 6), (19, 7)]);
            assert!(flora.seed_film(world) > 0, "fixture: film forms on the wet faces");
        }),
        // The last water gone: every face the map last read as water is dry now.
        13 => drain(sim.world_mut()),
        // A reverted passage edit before any warm sees it: a dig and its fill, the terrain
        // revision moved twice and the geometry as it was.
        14 => {
            set(sim.world_mut(), 2, 10, Material::Air);
            set(sim.world_mut(), 2, 10, Material::Soil);
        }
        // A dig whose fill comes two ticks later (saves between hold stale field graphs).
        16 => set(sim.world_mut(), 22, 1, Material::Air),
        18 => set(sim.world_mut(), 22, 1, Material::Soil),
        // The water map's only reader goes: no warm until a snail is due again.
        SNAIL_GOES => sim.edit(|e| e.remove_animal(snail)).expect("the snail stands"),
        // Water comes back while nobody reads it.
        23 => sim.with_layers_mut(|world, _, _| flood(world, &[(17, 6), (18, 6), (6, 9)])),
        // A new snail on its lineage's heuristic (what a load's driver hands every founder
        // body), a reader of the water map: its first warm reads the runs owed since the last.
        29 => sim.with_layers_mut(|world, _, fauna| {
            assert!(fauna.apply(world, FaunaCommand::IntroduceFounder { x: 16, z: 5, founder: Founder::RippleSnail, stores: StartingStores::HUNGRY, heading_rad: 1.0 }));
            let id = fauna.view().animals.iter().map(|a| a.id).max().unwrap();
            fauna.install_founder_controller(id, Founder::RippleSnail);
        }),
        // A flood and a drain inside the second period.
        31 => sim.with_layers_mut(|world, _, _| flood(world, &[(10, 2), (11, 2), (12, 2)])),
        38 => drain(sim.world_mut()),
        _ => {}
    }
}

/// What the twin's layer document and senses say at a save: the water map's read clock if the
/// save holds the map, and the active cells of the detritus, fungal and film fields.
#[derive(Clone, Debug, PartialEq)]
struct Held {
    water_read_through: Option<u64>,
    active: [usize; 3],
}

/// The layer's document (the core's saved fields by name) as a value tree; CBOR, since some of
/// its maps have keys that are not text.
fn doc(fauna: &Fauna) -> ciborium::Value {
    ciborium::Value::serialized(fauna).expect("the layer's document")
}

fn field<'a>(v: &'a ciborium::Value, key: &str) -> Option<&'a ciborium::Value> {
    v.as_map()?.iter().find(|(k, _)| k.as_text() == Some(key)).map(|(_, v)| v)
}

/// The held water map's read clock, `None` when the layer would save no map.
fn water_read_through(fauna: &Fauna) -> Option<u64> {
    let d = doc(fauna);
    let w = field(field(&d, "maps")?, "water")?;
    field(w, "read_through")?.as_integer().and_then(|i| u64::try_from(i).ok())
}

fn held(sim: &Sim) -> Held {
    let water_read_through = water_read_through(sim.fauna());
    let cues = serde_json::to_value(sim.senses().expect("ambient senses").snapshot()).unwrap();
    let active = ["detritus", "fungal", "film"].map(|f| cues[f]["levels"]["values"].as_array().map_or(0, |v| v.len() / 8));
    Held { water_read_through, active }
}

fn load(b: &Bytes, threads: usize, ids: &[u64; 3]) -> Sim {
    let (w, f, a) = saved::decode(&b.0, &b.1, &b.2, &[]).expect("the save reads");
    let mut sim = Sim::ambient(w, f, a, SimConfig { threads, overlap: true, water_every: 1 });
    drive_readers(&mut sim, ids);
    sim
}

/// The twin's run: its bytes after every tick through `LAST + AFTER`, and what it held at each
/// save.
fn twin(topology: Topology, threads: usize) -> (Vec<Bytes>, Vec<Held>, [u64; 3]) {
    let (mut sim, ids) = founded(topology, threads);
    let mut kept = vec![bytes(&sim)];
    let mut what = vec![held(&sim)];
    for _ in 0..LAST + AFTER {
        sim.step();
        events(&mut sim, ids[2]);
        kept.push(bytes(&sim));
        if kept.len() <= LAST + 1 {
            what.push(held(&sim));
        }
    }
    (kept, what, ids)
}

/// **Saved and loaded at every tick of two water-map periods, a world whose water, litter,
/// film, fungal source and terrain change inside them steps as the world never saved**, on a
/// ring and a torus, at 1, 2 and 8 threads. Each load is first saved again before a step (the
/// bytes it was read from), then stepped beside the twin, and loaded once more from its own save
/// `RELOAD_AT` ticks in (a load of a load).
#[test]
fn load_maps_every_tick_of_two_periods_steps_as_never_saved() {
    cubarium_voxel_sim::prepare_compute_pool(8);
    for topology in [Topology::Ring, Topology::Torus] {
        let mut serial: Option<Vec<Bytes>> = None;
        for threads in [1, 2, 8] {
            let (kept, what, ids) = twin(topology, threads);
            if threads == 1 {
                // The fixture does what it says, on the twin.
                assert!(what[6].water_read_through.is_some(), "{topology:?}: the map is held before any water");
                assert_eq!(what[3].active, [0, 0, 0], "{topology:?}: no field holds a cell before its source");
                assert!(what[13].water_read_through.is_some(), "{topology:?}: the map is held after the drain");
                assert!(what[14].water_read_through.is_none(), "{topology:?}: a dig and fill since the last warm drops the held map");
                let rt = what[28].water_read_through.expect("the map is held while no snail reads it");
                assert!(rt <= 21, "{topology:?}: no warm while no snail is due (read through {rt})");
                for (k, name) in ["detritus", "fungal", "film"].iter().enumerate() {
                    assert!(what.iter().any(|h| h.active[k] > 0), "{topology:?}: the {name} field holds cells at some save");
                }
                serial = Some(kept.clone());
            } else {
                let s = serial.as_ref().unwrap();
                let first = (0..kept.len()).find(|&t| kept[t] != s[t]);
                assert!(first.is_none(), "{topology:?}: the twin at {threads} threads parts from the serial twin at tick {first:?}");
            }
            let mut fails = Vec::new();
            for at in 0..=LAST {
                let mut sim = load(&kept[at], threads, &ids);
                if bytes(&sim) != kept[at] {
                    fails.push(format!("save at {at}: the load saves other bytes before its first step"));
                    continue;
                }
                for t in at + 1..=at + AFTER {
                    sim.step();
                    events(&mut sim, ids[2]);
                    let got = bytes(&sim);
                    if got != kept[t] {
                        let parts: Vec<&str> = [("world", got.0 == kept[t].0), ("plants", got.1 == kept[t].1), ("animals", got.2 == kept[t].2)]
                            .iter().filter(|p| !p.1).map(|p| p.0).collect();
                        fails.push(format!("save at {at}: {parts:?} differ at tick {t}"));
                        break;
                    }
                    if t == at + RELOAD_AT {
                        sim = load(&got, threads, &ids);
                    }
                }
            }
            assert!(fails.is_empty(), "{topology:?}, {threads} threads: {} of {} loads differ from the world never saved:\n{}", fails.len(), LAST + 1, fails.join("\n"));
        }
    }
}

/// The twin and a second identical run to tick `at`; the second's layers captured as a save
/// copies them, then its live world dug (the run going on while the copy waits to be written).
fn captured_then_dug(at: usize, copy: impl Fn(&Fauna) -> Fauna) -> (Vec<Bytes>, Bytes, [u64; 3]) {
    let (kept, _, ids) = twin(Topology::Torus, 1);
    let (mut live, _) = founded(Topology::Torus, 1);
    for _ in 0..at {
        live.step();
        events(&mut live, ids[2]);
    }
    assert!(bytes(&live) == kept[at], "fixture: the second run is the twin at {at}");
    let (w, f, a) = live.layers();
    let (w, f, a) = (w.clone(), f.clone(), copy(a));
    // The live world goes on: a dig that moves the passage geometry.
    set(live.world_mut(), 9, 11, Material::Air);
    live.step();
    (kept, (w.save(), cubarium_voxel_flora::snapshot::encode(&f), a.save()), ids)
}

fn steps_as_twin(kept: &[Bytes], at: usize, copy: &Bytes, ids: &[u64; 3]) -> Option<usize> {
    let mut sim = load(copy, 1, ids);
    (at + 1..=at + AFTER).find(|&t| {
        sim.step();
        events(&mut sim, ids[2]);
        bytes(&sim) != kept[t]
    })
}

/// **The session's save copy (`Fauna::clone_for_save`), taken at tick 13 (two ticks after the
/// last water went, so the held map is stale on most faces) and written after the live world was
/// dug, holds the capture**: its bytes are the twin's at 13 and, loaded, it steps as the twin.
#[test]
fn load_maps_a_frozen_save_copy_holds_the_capture_through_a_later_dig() {
    let at = 13;
    let (kept, copy, ids) = captured_then_dug(at, Fauna::clone_for_save);
    assert!(copy.2 == kept[at].2, "the copy's animal bytes are the capture's");
    assert!(copy == kept[at], "the copy's three layers are the capture's");
    assert_eq!(steps_as_twin(&kept, at, &copy, &ids), None, "the loaded copy parts from the twin");
}

/// **The app's on-demand save path** (`crates/cubarium/src/voxel/mod.rs`, `save_whole_to`)
/// copies the layers with plain clones and writes them off the loop while it runs on. The same
/// capture, through `Fauna::clone`, must also hold what the world held at the capture.
#[test]
fn load_maps_a_plain_clone_save_copy_holds_the_capture_through_a_later_dig() {
    let at = 13;
    let (kept, copy, ids) = captured_then_dug(at, Fauna::clone);
    assert!(copy.2 == kept[at].2, "the plain clone's animal bytes are the capture's (a dig on the live world after the copy changed them)");
    assert_eq!(steps_as_twin(&kept, at, &copy, &ids), None, "the loaded plain clone parts from the twin");
}

/// **An old save (written by main at 38f4c22db, before LOAD-MAPS: no water map, no
/// `ambient_cues`) loads as it did before the package**: its senses are the founding's settle
/// against the loaded layers (`Senses::with_cue` + `settle`, the construction `create::ready_sim`
/// and `Sim::ambient` made before this package), and it steps 30 ticks without a panic.
/// REMAINS (flora schema 47) refuses the old plants file; its plants are the same scene's at
/// tick 60 written by this build (`load-equal-plants-48.bin`, rewritten at flora schema 48 when
/// the plant clock began saving each stand's and vine's last visit), beside the old world and
/// animals.
#[test]
fn load_maps_an_old_save_settles_its_fields_as_before_and_steps() {
    let unz = |b: &[u8]| cubarium_voxel::savefile::decompress(b).expect("decompresses").into_owned();
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../cubarium-voxel-fauna/src/testdata/");
    let read = |name: &str| unz(&std::fs::read(format!("{dir}{name}")).expect("the old save's file"));
    let (w, f, a) = (read("load-equal-old-world.bin"), read("load-equal-plants-48.bin"), read("load-equal-old-animals.bin"));
    let (world, flora, fauna) = saved::decode(&w, &f, &a, &[]).expect("the old save reads");
    assert!(water_read_through(&fauna).is_none(), "fixture: an old save holds no water map");
    let mut before = cubarium_voxel_fauna::Senses::with_cue(fauna.config().cue);
    before.settle(&world.view(), &flora.view());
    let mut sim = Sim::ambient(world, flora, fauna, SimConfig { threads: 1, overlap: true, water_every: 1 });
    let settled = serde_json::to_value(before.snapshot()).unwrap();
    let now = serde_json::to_value(sim.senses().expect("ambient senses").snapshot()).unwrap();
    assert!(settled["detritus"]["levels"]["values"].as_array().is_some_and(|v| !v.is_empty()), "fixture: the old world's litter settles a field");
    assert_eq!(now, settled, "an old save's fields are the initial settle");
    for _ in 0..30 {
        sim.step();
    }
    assert!(water_read_through(sim.fauna()).is_some(), "the loaded old world holds a water map once warmed");
}



/// **Measurement, not a check** (ignored; run by hand): what each part of LOAD-MAPS adds to a
/// big world's animal save. `CUBARIUM_LOAD_MAPS_FIXTURE` names a whole save's directory (World
/// 5: `runs/sim-bench/fixtures/world5-162129` in the main checkout) and
/// `CUBARIUM_LOAD_MAPS_TICKS` the ticks at which to measure (comma separated, ascending). At
/// each: the animal file decoded and compressed, the cue payload (`ambient_cues`) whole and per
/// field (cells, the gap and value bytes, each alone compressed), each value byte plane alone
/// compressed, and, at the last, the water map's share (the same save once a dig on the live
/// world drops the held map from it).
#[test]
#[ignore = "a measurement on a big fixture, run by hand"]
fn load_maps_measure_world_save_parts() {
    use cubarium_voxel::savefile::{compress, decompress};
    let Ok(dir) = std::env::var("CUBARIUM_LOAD_MAPS_FIXTURE") else { return };
    let ticks: Vec<u64> = std::env::var("CUBARIUM_LOAD_MAPS_TICKS").unwrap_or_else(|_| "0".into()).split(',').map(|t| t.trim().parse().unwrap()).collect();
    let file = |prefix: &str| {
        let e = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).find(|p| p.file_name().unwrap().to_str().unwrap().starts_with(prefix)).unwrap();
        let raw = std::fs::read(&e).unwrap();
        (raw.len(), decompress(&raw).unwrap().into_owned())
    };
    let started = std::time::Instant::now();
    let (_, w) = file("world-");
    let (_, f) = file("flora-");
    let (fauna_file, a) = file("fauna-");
    let world = World::load(&w).unwrap();
    let flora = cubarium_voxel_flora::snapshot::decode_in_world(&f, &world).unwrap();
    let mut fauna = saved::decode_fauna_in_world(&a, &world).unwrap();
    saved::restore(&mut fauna, &[]).unwrap();
    eprintln!("MEASURE fixture animal file {fauna_file} B compressed, {} B decoded; loaded in {:.0?}", a.len(), started.elapsed());
    let first = fauna.save();
    eprintln!("MEASURE this code's save before any Sim: {} B decoded, {} B compressed", first.len(), compress(&first).len());
    let mut sim = Sim::ambient(world, flora, fauna, SimConfig { threads: 4, overlap: true, water_every: 1 });
    eprintln!("MEASURE assembled at {:.0?}", started.elapsed());
    let mut at = 0u64;
    for &t in &ticks {
        while at < t {
            sim.step();
            at += 1;
        }
        let save = sim.fauna().save();
        let cues = cubarium_voxel::statecodec::encode(&sim.senses().unwrap().snapshot());
        eprintln!("MEASURE tick +{t} ({:.0?}): animal save {} B decoded, {} B compressed; water map held: {:?}; ambient_cues {} B raw, {} B alone compressed",
            started.elapsed(), save.len(), compress(&save).len(), water_read_through(sim.fauna()).is_some(), cues.len(), compress(&cues).len());
        let snap = serde_json::to_value(sim.senses().unwrap().snapshot()).unwrap();
        let bytes_of = |v: &serde_json::Value| -> Vec<u8> { v.as_array().unwrap().iter().map(|b| b.as_u64().unwrap() as u8).collect() };
        for name in ["detritus", "fungal", "film"] {
            let gaps = bytes_of(&snap[name]["levels"]["gaps"]);
            let values = bytes_of(&snap[name]["levels"]["values"]);
            let n = values.len() / 8;
            let planes: Vec<usize> = (0..8).map(|p| if n == 0 { 0 } else { compress(&values[p * n..(p + 1) * n]).len() }).collect();
            eprintln!("MEASURE   {name}: {n} cells; gaps {} B ({} compressed), values {} B ({} compressed); value planes low..high compressed {planes:?}",
                gaps.len(), compress(&gaps).len(), values.len(), compress(&values).len());
        }
        eprintln!("MEASURE   trends {} B", bytes_of(&snap["trends"]).len());
    }
    let with = sim.fauna().save();
    let d = doc(sim.fauna());
    let facts = field(field(field(&d, "maps").unwrap_or(&ciborium::Value::Null), "water").unwrap_or(&ciborium::Value::Null), "facts").and_then(|v| v.as_bytes().map(|b| b.len()));
    let (x, z) = (0, 0);
    let top = (0..sim.world().config().height).rev().find(|&y| sim.world().view().material_at(x, y, z) != Material::Air);
    if let Some(y) = top {
        sim.world_mut().apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Air });
    }
    let without = sim.fauna().save();
    eprintln!("MEASURE water map facts {facts:?} B raw; save with map {} B decoded / {} B compressed, without (after a dig) {} / {}",
        with.len(), compress(&with).len(), without.len(), compress(&without).len());
}
