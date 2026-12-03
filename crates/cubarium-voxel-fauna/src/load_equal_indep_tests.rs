//! **LOAD-EQUAL-TESTS (independent pass): a world saved and loaded carries on as the world
//! never saved.**
//!
//! The law (the package's brief): for a small world, the three saved files (world, plants,
//! animals) of a run that saved and loaded at tick N equal, byte for byte after every later
//! tick, those of the run that never saved, for any N and any thread count. Every expectation
//! here is the never-saved twin's own bytes (or, for a rule, the rule worked by hand), never
//! the loaded run's output. Each sweep records what was under way at every save it loads, so
//! the coverage is shown, not hoped for.

use super::beacon_live_tests::scene_on;
use crate::{Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::{Command as WorldCommand, Material, Topology, World};
use cubarium_voxel_flora::{Flora, Site};
use std::collections::BTreeMap;

/// The three layers' saved bytes.
type Bytes = (Vec<u8>, Vec<u8>, Vec<u8>);

fn save(world: &World, flora: &Flora, fauna: &Fauna) -> Bytes {
    (world.save(), cubarium_voxel_flora::snapshot::encode(flora), fauna.save())
}

/// Every founder body handed its lineage's heuristic (what a load's driver does).
fn drive(fauna: &mut Fauna) {
    let teachers = fauna.config.teachers;
    let bodies: Vec<(u64, Founder)> = fauna.animals().iter().filter_map(|a| a.founder.map(|f| (a.id, f))).collect();
    for (id, f) in bodies {
        fauna.set_controller(id, crate::heuristic(f, teachers));
    }
}

/// A load as the sim does it: the layers read back, the animals' routes (and scent field)
/// prepared on the loaded world, every body driven again.
fn load(b: &Bytes, threads: usize) -> (World, Flora, Fauna) {
    let world = World::load(&b.0).expect("world loads");
    let flora = cubarium_voxel_flora::snapshot::decode_in_world(&b.1, &world).expect("flora loads");
    let mut fauna = Fauna::load_in_world(&b.2, &world).expect("fauna loads");
    fauna.prepare_routes(&world.view(), threads);
    drive(&mut fauna);
    (world, flora, fauna)
}

/// One tick in the schedule's order: water, the plant clock, the animals.
fn tick(world: &mut World, flora: &mut Flora, fauna: &mut Fauna, threads: usize) {
    // Replay the flood on either side of the checkpoint. Its faces change
    // between successive ripple-snail reads on both the ring and the torus.
    if fauna.tick == 111 {
        world.apply(WorldCommand::AddWater { x: 13, y: 4, z: 6, volume_m3: world.config().voxel_volume() });
    }
    world.step();
    flora.step_clocked(world, threads);
    fauna.step_with(world, flora, threads);
}

fn pool_of_eight() {
    bevy_tasks::ComputeTaskPool::get_or_init(|| bevy_tasks::TaskPoolBuilder::new().num_threads(8).build());
    assert!(crate::par::pool_threads() >= 2, "the compute pool has workers");
}

/// The beacon scene (flowers, glowcaps, a vine wall) on `topology` with every kind it can
/// hold introduced at tick 0 and driven: bellwings, seedporters, lanternjaws, frondgrazers,
/// littershredders, capgnawers, ripple-snails, a Veilhound pack on a den, two buried clutches
/// and a cohort of bellwing larvae on the vine. Not yet stepped (a save of it is a tick-0 save).
fn populated(seed: u64, topology: Topology) -> (World, Flora, Fauna) {
    let (world, flora, faces, ..) = scene_on(seed, topology);
    let mut fauna = Fauna::new(FaunaConfig::default());
    let d = world.config().depth;
    let kinds = [
        Founder::Bellwing,
        Founder::Seedporter,
        Founder::Lanternjaw,
        Founder::Browser,
        Founder::Blind,
        Founder::Capgnawer,
        Founder::RippleSnail,
    ];
    for k in 0..21u32 {
        let founder = kinds[k as usize % kinds.len()];
        let (x, z) = (2 + (k * 7) % 26, (k * 5 + seed as u32) % d);
        fauna.apply(&world, Command::IntroduceFounder { x: i64::from(x), z, founder, stores: StartingStores::FULL, heading_rad: 0.3 * f64::from(k) });
    }
    let pack = fauna.apply(&world, Command::FoundPack { den: Site { x: 14, y: 3, z: 6 }, founder: Founder::Chorister, stores: StartingStores::FULL, heading_rad: 0.0 });
    assert!(pack, "fixture {seed}: a Veilhound pack");
    for (lineage, x) in [(Founder::Lanternjaw, 6u32), (Founder::Bellwing, 20)] {
        fauna.apply(&world, Command::BuryClutch { site: Site { x, y: 3, z: 3 }, lineage, eggs: 4 });
    }
    let vine = flora.view().cover.vines()[0].id;
    let sc = fauna.config().founder(Founder::Bellwing).core;
    let organic = 20.0 * 2.0 * sc.reproduction.egg_organic;
    let cohort = crate::larva::Cohort {
        count: 20.0,
        organic,
        mineral: sc.n_tissue * organic,
        energy: sc.energy_density * organic,
        age_s: sc.reproduction.incubation_s + 1.0,
        unfed_s: 0.0,
        mother: None,
    };
    let root = Site { x: faces[0].x - 1, y: faces[0].y - 1, z: faces[0].z };
    fauna.introduce_larvae_on(&flora, Founder::Bellwing, crate::larva::LarvaHost::Vine(vine), root, Some(faces[0]), cohort);
    drive(&mut fauna);
    (world, flora, fauna)
}

/// **What is under way in `fauna`** at a save: each kind of a body's state in the middle of
/// something (by its side-table name), the calls in the air, the callers inside a cooldown and
/// those whose cooldown ends on the first tick after a load, scent laid, the pack's and the
/// lanternjaws' hunts by stage, bodies off the ground, riders and eaters.
fn under_way(world: &World, fauna: &Fauna) -> Vec<String> {
    let s = fauna.side();
    let mut out: Vec<String> = Vec::new();
    macro_rules! kinds {
        ($($k:ident),* $(,)?) => { $( if !s.$k.is_empty() { out.push(stringify!($k).to_string()); } )* };
    }
    kinds!(
        walk_targets, walk_pending, walk_shun, wading, trapped, drop_plans, rove, forage, call_answer, excursions, mother_seen,
        route_flee, check_walks, nest_trips, nest_flights, forced_own, lying_up, kickers_seen, flushes, host_quests, pit_escape,
        hatch_quests, pressed, hounds, heard, rest_asks, tree_checks, groom_contacts,
    );
    if s.wading.values().any(|w| w.read.as_ref().is_some_and(|(_, pocket, faces)| *pocket && faces.len() >= 2)) {
        out.push("a wade with a pocket of several faces".into());
    }
    if !fauna.calls.is_empty() {
        out.push("calls in the air".into());
    }
    let next = fauna.tick + 1;
    for (&(id, kind), &at) in fauna.last_call.iter() {
        let Some(f) = fauna.animals().iter().find(|a| a.id == id).and_then(|a| a.founder) else { continue };
        let cool = ((fauna.config().founder(f).calls.cooldown_s[kind as usize] / cubarium_voxel::DT).round() as u64).max(1);
        if at + cool == next {
            out.push("a cooldown ending on the load tick".into());
        } else if at + cool > next {
            out.push("a caller inside its cooldown".into());
        }
    }
    let view = world.view();
    if fauna.animals().iter().any(|a| fauna.scent.read(&view, a).iter().any(|r| r.level > 0.0)) {
        out.push("scent laid".into());
    }
    for p in fauna.packs() {
        if p.target.is_some() {
            out.push("a Veilhound pack chasing".into());
        }
        if p.feast.is_some() {
            out.push("a Veilhound pack at its carcass".into());
        }
    }
    for a in fauna.animals() {
        let who = match a.founder {
            Some(Founder::Chorister) => "Veilhound",
            Some(f) => f.name(),
            None => "body",
        };
        if let Some(st) = a.strike {
            out.push(format!("a {who} strike in {:?}", st.phase));
        }
        if a.mobility.mode != crate::MobilityMode::Ground {
            out.push(format!("a {who} {:?}", a.mobility.mode));
        }
        if a.attached.is_some() {
            out.push("a rider on its host".into());
        }
        if a.eating {
            out.push(format!("a {who} eating"));
        }
    }
    if !fauna.view().clutches.is_empty() {
        out.push("clutches".into());
    }
    out.sort();
    out.dedup();
    out
}

/// **One sweep**: run the populated scene `run + after` ticks at `threads`, keeping every
/// tick's bytes (the twin that never saved); load the save of every `every`-th tick up to
/// `run` (tick 0 included) and step it `after` ticks beside the twin's bytes. Records what was
/// under way at each loaded save into `seen` (how many saves held it) and every first
/// difference into `fails`.
fn sweep(seed: u64, topology: Topology, run: u32, after: u32, every: u32, threads: usize, seen: &mut BTreeMap<String, u32>, fails: &mut Vec<String>) -> usize {
    let (mut w, mut f, mut a) = populated(seed, topology);
    // The never-saved run is a real run: prepared at founding as `Sim::new` prepares it (and as
    // a load prepares the layer it reads back).
    a.prepare_routes(&w.view(), threads);
    let mut kept = vec![save(&w, &f, &a)];
    let mut ways = vec![under_way(&w, &a)];
    for _ in 0..run + after {
        tick(&mut w, &mut f, &mut a, threads);
        kept.push(save(&w, &f, &a));
        ways.push(under_way(&w, &a));
    }
    assert_ne!(kept[0], kept[kept.len() - 1], "fixture {seed}: the world moved");
    let mut cases = 0;
    for at in (0..=run as usize).step_by(every as usize) {
        for k in &ways[at] {
            *seen.entry(k.clone()).or_default() += 1;
        }
        let (mut lw, mut lf, mut la) = load(&kept[at], threads);
        for t in 1..=after as usize {
            tick(&mut lw, &mut lf, &mut la, threads);
            let got = save(&lw, &lf, &la);
            let want = &kept[at + t];
            let layer = [("world", got.0 == want.0), ("plants", got.1 == want.1), ("animals", got.2 == want.2)];
            let bad: Vec<&str> = layer.iter().filter(|(_, same)| !same).map(|(n, _)| *n).collect();
            if !bad.is_empty() {
                fails.push(format!(
                    "seed {seed} {topology:?} {threads} thr: saved at tick {at}, {bad:?} differ {t} ticks after the load; under way at the save: {:?}",
                    ways[at]
                ));
                break;
            }
        }
        cases += 1;
    }
    cases
}

fn verdict(what: &str, cases: usize, seen: &BTreeMap<String, u32>, fails: &[String], must: &[&str]) {
    eprintln!("{what}: {cases} loads; under way at the saves loaded (saves holding it): {seen:#?}");
    let missing: Vec<&&str> = must.iter().filter(|k| !seen.contains_key(**k)).collect();
    let with_calls = fails.iter().filter(|f| f.contains("calls in the air")).count();
    assert!(
        fails.is_empty() && missing.is_empty(),
        "{what}: {} of {cases} loads differ from the run never saved ({with_calls} of them saved with calls in the air); fixture: never under way at a save loaded: {missing:?}; first ones:\n{}",
        fails.len(),
        fails.iter().take(12).cloned().collect::<Vec<_>>().join("\n")
    );
}

/// The state under way a sweep must have shown at some save it loaded (a fixture check:
/// without it the equality could pass on a world where nothing was in the middle of
/// anything).
const MUST_SEE: &[&str] = &[
    "walk_targets",
    "wading",
    "trapped",
    "rove",
    "forage",
    "check_walks",
    "flushes",
    "pressed",
    "hounds",
    "heard",
    "a caller inside its cooldown",
    "scent laid",
    "a Veilhound pack chasing",
    "a Veilhound pack at its carcass",
    "a Veilhound strike in Windup",
    "a Veilhound strike in Lunge",
    "a Veilhound strike in Recovery",
    "a lanternjaw strike in Windup",
    "a lanternjaw strike in Lunge",
    "a lanternjaw strike in Recovery",
    "a bellwing Fly",
    "a bellwing Perched",
    "clutches",
];

/// **Every tick of a ring run saved, loaded and stepped equals the run never saved** (tick 0
/// included; seeds 5, 23 and 41; one thread): ten ticks after each of 121 saves per seed, and
/// 100 ticks after the saves at ticks 60 and 120 (a cooldown, a hunt or a quest that only
/// shows late).
#[test]
fn every_tick_of_a_ring_run_saved_and_loaded_steps_as_the_run_never_saved() {
    let (mut seen, mut fails, mut cases) = (BTreeMap::new(), Vec::new(), 0);
    for seed in [5u64, 23, 41] {
        cases += sweep(seed, Topology::Ring, 120, 10, 1, 1, &mut seen, &mut fails);
        cases += sweep(seed, Topology::Ring, 120, 100, 60, 1, &mut BTreeMap::new(), &mut fails);
    }
    verdict("ring, one thread", cases, &seen, &fails, MUST_SEE);
}

/// **The same on a torus** (x and z wrap; seeds 7 and 77), every tick of 120 saved.
#[test]
fn every_tick_of_a_torus_run_saved_and_loaded_steps_as_the_run_never_saved() {
    let (mut seen, mut fails, mut cases) = (BTreeMap::new(), Vec::new(), 0);
    for seed in [7u64, 77] {
        cases += sweep(seed, Topology::Torus, 120, 10, 1, 1, &mut seen, &mut fails);
    }
    verdict("torus, one thread", cases, &seen, &fails, &[]);
}

/// **At two threads and at eight** (the twin stepped at the same count): every third tick of
/// 120 saved, on a ring (seed 5) and a torus (seed 77).
#[test]
fn saved_and_loaded_at_two_and_eight_threads_steps_as_the_run_never_saved() {
    pool_of_eight();
    let (mut seen, mut fails, mut cases) = (BTreeMap::new(), Vec::new(), 0);
    for threads in [2usize, 8] {
        cases += sweep(5, Topology::Ring, 120, 10, 3, threads, &mut seen, &mut fails);
        cases += sweep(77, Topology::Torus, 120, 10, 3, threads, &mut seen, &mut fails);
    }
    verdict("two and eight threads", cases, &seen, &fails, &[]);
}

/// **A save right after a terrain edit** (the scent field's graph is then older than the
/// terrain; the brief: the levels are dropped on a load by design, so the law is that the
/// loaded run steps as the never-saved one, whatever that one does with its levels). A rock
/// set on the soil at tick 60 with scent laid, saves at the edit and on each of the next 11
/// ticks (across the field's next update), each loaded and stepped 30 ticks beside the twin.
#[test]
fn a_save_right_after_a_terrain_edit_steps_as_the_run_never_saved() {
    let (mut seen, mut fails, mut cases) = (BTreeMap::new(), Vec::new(), 0);
    for seed in [5u64, 23] {
        let (mut w, mut f, mut a) = populated(seed, Topology::Ring);
        for _ in 0..60 {
            tick(&mut w, &mut f, &mut a, 1);
        }
        assert!(under_way(&w, &a).iter().any(|k| k == "scent laid"), "fixture {seed}: scent laid before the edit");
        let before = w.terrain_version();
        w.apply(WorldCommand::SetMaterial { x: 1, y: 4, z: 1, material: Material::Rock });
        assert_ne!(w.terrain_version(), before, "fixture {seed}: the edit moved the terrain");
        let mut kept = vec![save(&w, &f, &a)];
        let mut ways = vec![under_way(&w, &a)];
        for _ in 0..12 + 30 {
            tick(&mut w, &mut f, &mut a, 1);
            kept.push(save(&w, &f, &a));
            ways.push(under_way(&w, &a));
        }
        for at in 0..12usize {
            for k in &ways[at] {
                *seen.entry(k.clone()).or_default() += 1;
            }
            let (mut lw, mut lf, mut la) = load(&kept[at], 1);
            for t in 1..=30usize {
                tick(&mut lw, &mut lf, &mut la, 1);
                let got = save(&lw, &lf, &la);
                let want = &kept[at + t];
                if got != *want {
                    let layers: Vec<&str> =
                        [("world", got.0 == want.0), ("plants", got.1 == want.1), ("animals", got.2 == want.2)].iter().filter(|x| !x.1).map(|x| x.0).collect();
                    fails.push(format!("seed {seed}: saved {at} ticks after the edit, {layers:?} differ {t} ticks after the load; under way: {:?}", ways[at]));
                    break;
                }
            }
            cases += 1;
        }
    }
    verdict("a terrain edit", cases, &seen, &fails, &["scent laid"]);
}

/// **Saved twice in a row, and a load of a load's save** (seed 5, saved at the first quiet
/// tick past 120 with two callers or more cooling: their cooldowns are a hash map in the
/// running layer): a load saved again writes the bytes it was read from (every layer), its
/// load steps as the run never saved; and a run saved, loaded, stepped five ticks, saved and
/// loaded again steps on as the run never saved.
#[test]
fn a_load_saved_again_writes_its_bytes_and_a_load_of_a_load_steps_as_the_run_never_saved() {
    let (mut w, mut f, mut a) = populated(5, Topology::Ring);
    let mut n = 0;
    while n < 120 || a.last_call.len() < 2 || !a.calls.is_empty() {
        tick(&mut w, &mut f, &mut a, 1);
        n += 1;
        assert!(n < 600, "fixture: a quiet tick with two callers cooling in 600 ticks");
    }
    let mut kept = vec![save(&w, &f, &a)];
    for _ in 0..30 {
        tick(&mut w, &mut f, &mut a, 1);
        kept.push(save(&w, &f, &a));
    }
    let first = &kept[0];
    let (w1, f1, a1) = load(first, 1);
    let second = save(&w1, &f1, &a1);
    assert!(second.0 == first.0, "the world's bytes, saved again");
    assert!(second.1 == first.1, "the plants' bytes, saved again");
    assert!(second.2 == first.2, "the animals' bytes, saved again");
    let (mut w2, mut f2, mut a2) = load(&second, 1);
    for t in 1..=30 {
        tick(&mut w2, &mut f2, &mut a2, 1);
        assert!(save(&w2, &f2, &a2) == kept[t], "a load of a load's save, {t} ticks on");
    }
    // Saved, loaded, stepped five ticks, saved and loaded again.
    let (mut w3, mut f3, mut a3) = load(first, 1);
    for _ in 0..5 {
        tick(&mut w3, &mut f3, &mut a3, 1);
    }
    let (mut w4, mut f4, mut a4) = load(&save(&w3, &f3, &a3), 1);
    for t in 6..=30 {
        tick(&mut w4, &mut f4, &mut a4, 1);
        assert!(save(&w4, &f4, &a4) == kept[t], "saved twice in a row, {t} ticks after the first save");
    }
}

/// **A layer read back writes the bytes it was read from, before any driver is installed**
/// (a tool that reads a save and writes it again, or a save taken between the decode and
/// the drivers' install): the heuristics' memory a save carries is part of those bytes.
#[test]
fn a_layer_read_back_writes_its_bytes_before_its_drivers_are_installed() {
    let (mut w, mut f, mut a) = populated(5, Topology::Ring);
    for _ in 0..50 {
        tick(&mut w, &mut f, &mut a, 1);
    }
    let bytes = a.save();
    let back = Fauna::load(&bytes).expect("loads");
    assert!(back.save() == bytes, "a layer read back and saved before its drivers are installed writes other bytes");
}

/// **A Veilhound's lie-up is history a load keeps, both ways.** The lie-up rule (HOUND-WOUND,
/// with hysteresis): a hound lies up at `lie_up_wound`, and one lying up gets up under
/// `hunt_again_wound`. A hound wounded between the two that is **not** lying up (its wound
/// rose without reaching `lie_up_wound`) hunts on; one wounded the same that **is** lying up
/// stays down. Worked by hand from the rule: a load must leave each as it was, and the
/// loaded world steps as the world never saved.
#[test]
fn a_veilhound_wounded_between_the_lie_up_thresholds_loads_as_it_was() {
    let (mut w, mut f, mut a) = populated(5, Topology::Ring);
    for _ in 0..5 {
        tick(&mut w, &mut f, &mut a, 1);
    }
    let tac = a.config().founder(Founder::Chorister).pack.expect("the Veilhound has a pack").tactics;
    assert!(tac.enabled && tac.hunt_again_wound < tac.lie_up_wound, "fixture: the lie-up has two thresholds");
    let mid = 0.5 * (tac.hunt_again_wound + tac.lie_up_wound);
    let hounds: Vec<u64> = a.animals().iter().filter(|x| x.founder == Some(Founder::Chorister) && x.pack.is_some_and(|m| !m.pup)).map(|x| x.id).collect();
    assert!(hounds.len() >= 2, "fixture: two adult Veilhounds ({})", hounds.len());
    let (up, down) = (hounds[0], hounds[1]);
    for id in [up, down] {
        a.body_mut(id).wound = mid;
    }
    a.side_mut(|t| {
        t.lying_up.remove(&up);
        t.lying_up.insert(down, crate::side::On);
    });
    let bytes = save(&w, &f, &a);
    let (mut lw, mut lf, mut la) = load(&bytes, 1);
    assert!(la.side().lying_up.get(&down).is_some(), "a hound lying up loads lying up");
    assert!(la.side().lying_up.get(&up).is_none(), "a hound between the thresholds that was up loads up (it was not lying up)");
    assert_eq!(format!("{:?}", la.side().hounds.get(&up)), format!("{:?}", a.side().hounds.get(&up)), "its hunting memory loads as it was");
    for t in 1..=20 {
        tick(&mut w, &mut f, &mut a, 1);
        tick(&mut lw, &mut lf, &mut la, 1);
        assert!(save(&lw, &lf, &la) == save(&w, &f, &a), "{t} ticks after the load the world differs from the world never saved");
    }
}

/// A founder's changed mass scale must reach the living body through replace_config.
#[test]
fn moved_fauna_mass_rescales_the_body_and_keeps_saved_lie_up() {
    use cubarium_voxel::registry::{Range, Registry, Row};
    let (_, _, mut fauna) = populated(5, Topology::Ring);
    let founder = Founder::Chorister;
    let ix = founder.index();
    let id = fauna.animals().iter().find(|a| a.founder == Some(founder)).unwrap().id;
    fauna.side_mut(|t| { t.lying_up.insert(id, crate::side::On); });
    let mut defaults = fauna.config().clone();
    defaults.founders[ix].mass_scale = 6.0;
    let path = format!("fauna.founders.{ix}.mass_scale");
    let table = Registry::new("fauna", vec![Row::new(path, "-", Range::positive(), "").retired(&[3.0])], vec![], vec![]);
    for (saved, expected) in [(3.0, 6.0), (4.0, 4.0)] {
        let mut config = fauna.config().clone();
        config.founders[ix].mass_scale = saved;
        fauna.replace_config(config).unwrap();
        let body = fauna.animal_by_id(id).unwrap().body;
        let loaded = crate::snapshot::decode_over(&fauna.save(), &defaults, &table).unwrap();
        assert_eq!(loaded.config().founders[ix].mass_scale, expected);
        assert_eq!(loaded.animal_by_id(id).unwrap().body, body * (expected / saved));
        assert!(loaded.lying_up(id));
    }
}

/// A file from before lie-up was saved has no key. Give two adults the same wound,
/// removing just one's key so the same load exercises both the legacy rule and saved nil.
#[test]
fn only_a_missing_lie_up_field_seeds_a_wounded_veilhound() {
    let (_, _, mut fauna) = populated(5, Topology::Ring);
    let tac = fauna.config().founder(Founder::Chorister).pack.unwrap().tactics;
    let adults: Vec<_> = fauna.animals().iter().filter(|a| a.pack.is_some_and(|m| !m.pup)).map(|a| a.id).take(2).collect();
    let [old, up] = adults[..] else { panic!("fixture needs two pack adults") };
    for id in [old, up] {
        assert!(!fauna.lying_up(id));
        fauna.body_mut(id).wound = (tac.hunt_again_wound + tac.lie_up_wound) * 0.5;
    }
    let mut doc: ciborium::Value = cubarium_voxel::statecodec::decode(&fauna.save()).unwrap();
    let bodies = doc.as_map_mut().unwrap().iter_mut().find(|(k, _)| k.as_text() == Some("bodies")).unwrap();
    let row = &mut bodies.1.as_array_mut().unwrap()[fauna.animals().iter().position(|a| a.id == old).unwrap()];
    let side = row.as_array_mut().unwrap()[1].as_map_mut().unwrap();
    let pos = side.iter().position(|(k, _)| k.as_text() == Some("lying_up")).unwrap();
    assert_eq!(side.remove(pos).1, ciborium::Value::Null);
    let loaded = Fauna::load(&cubarium_voxel::statecodec::encode(&doc)).unwrap();
    assert!(loaded.lying_up(old));
    let pose = fauna.view().animal(old).unwrap().pose;
    assert_eq!(loaded.side().hounds.get(&old).unwrap().gave_up_at, [pose.x, pose.z]);
    assert!(!loaded.lying_up(up));
}

/// **Calls in the air at a save are heard after the load.** A call is emitted in one tick's
/// decisions and heard at the next tick's start, so a save between the two holds calls not
/// yet heard; the world never saved hears them on its next tick. The first tick (seed 5, ring)
/// that ends with calls in the air is saved and loaded: the loaded layer holds the same calls,
/// and after one tick its bodies' call records (and its bytes) are the never-saved world's.
#[test]
fn calls_in_the_air_at_a_save_are_heard_after_the_load() {
    pool_of_eight();
    for threads in [1, 2, 8] {
        let (mut w, mut f, mut a) = populated(5, Topology::Ring);
        let mut n = 0;
        while a.calls.is_empty() {
            tick(&mut w, &mut f, &mut a, threads);
            n += 1;
            assert!(n < 400, "fixture: a call in 400 ticks");
        }
        let (mut lw, mut lf, mut la) = load(&save(&w, &f, &a), threads);
        let calls = a.calls.len();
        assert_eq!(la.calls.len(), calls, "the {calls} calls in the air at the save (tick {n}) come back");
        assert_eq!(la.calls, a.calls, "call contents and hearing order at {threads} threads");
        tick(&mut w, &mut f, &mut a, threads);
        tick(&mut lw, &mut lf, &mut la, threads);
        let heard = |x: &Fauna| format!("{:?}", x.side().heard.iter().collect::<BTreeMap<_, _>>());
        assert_eq!(heard(&la), heard(&a), "one tick after the load the call records are the world never saved's");
        assert!(save(&lw, &lf, &la) == save(&w, &f, &a), "one tick after the load the bytes are the world never saved's");
    }
}

/// **A cooldown that ends on the first tick after a load** (the boundary of `tick < at +
/// cooldown`): every caller's last call of each kind set so its cooldown ends exactly on the
/// next tick, saved and loaded; both runs step 40 ticks and agree after each (the caller may
/// call again on that tick in both, or in neither).
#[test]
fn a_cooldown_ending_on_the_load_tick_ends_there_in_both_runs() {
    let (mut w, mut f, mut a) = populated(5, Topology::Ring);
    // Past the longest cooldown (so `at` can be set back that far), with a caller on record
    // and no calls in the air (a separate test's case).
    let mut n = 0;
    while n < 150 || a.last_call.is_empty() || !a.calls.is_empty() {
        tick(&mut w, &mut f, &mut a, 1);
        n += 1;
        assert!(n < 600, "fixture: a quiet tick with a caller on record in 600 ticks");
    }
    let next = a.tick + 1;
    let founder: BTreeMap<u64, Founder> = a.animals().iter().filter_map(|x| x.founder.map(|f| (x.id, f))).collect();
    let ends: Vec<((u64, u8), u64)> = a
        .last_call
        .iter()
        .filter_map(|(&(id, kind), _)| {
            let f = founder.get(&id)?;
            let cool = ((a.config().founder(*f).calls.cooldown_s[kind as usize] / cubarium_voxel::DT).round() as u64).max(1);
            Some(((id, kind), next.checked_sub(cool)?))
        })
        .collect();
    assert!(!ends.is_empty(), "fixture: a caller to set");
    for (k, at) in &ends {
        a.last_call.insert(*k, *at);
    }
    assert!(under_way(&w, &a).iter().any(|k| k == "a cooldown ending on the load tick"), "fixture: a cooldown ends on the load tick");
    let (mut lw, mut lf, mut la) = load(&save(&w, &f, &a), 1);
    for t in 1..=40 {
        tick(&mut w, &mut f, &mut a, 1);
        tick(&mut lw, &mut lf, &mut la, 1);
        assert!(save(&lw, &lf, &la) == save(&w, &f, &a), "{t} ticks after the load the world differs from the world never saved");
    }
}

/// Check every body's levels and gradients on the saved terrain, then at the first tick's
/// read stage for a caller that decoded the animal layer before it had the terrain.
#[test]
fn scent_is_ready_at_world_decode_and_at_the_first_read_after_a_bare_decode() {
    let (mut world, mut flora, mut fauna) = populated(5, Topology::Ring);
    for _ in 0..crate::UPDATE_TICKS {
        tick(&mut world, &mut flora, &mut fauna, 1);
    }
    let view = world.view();
    let readings = |f: &Fauna| f.animals().iter().map(|a| {
        (a.id, f.scent.read(&view, a).map(|r| [r.level.to_bits(), r.gx.to_bits(), r.gz.to_bits()]))
    }).collect::<Vec<_>>();
    let expected = readings(&fauna);
    assert!(expected.iter().any(|(_, channels)| channels.iter().any(|r| f64::from_bits(r[0]) > 0.0)));
    let bytes = fauna.save();
    let restored = Fauna::load_in_world(&bytes, &world).unwrap();
    assert_eq!(readings(&restored), expected);

    let mut bare = Fauna::load(&bytes).unwrap();
    bare.begin_tick(&world, &mut flora.clone());
    fauna.begin_tick(&world, &mut flora);
    assert_eq!(readings(&bare), readings(&fauna));
}

/// **The scent a body smells after a load is what it smells in the world never saved**, also
/// when the terrain moved since the field's last update (seed 5, a rock set at tick 60 with
/// scent laid and no calls in the air, saved at once): each body's reading after each of the
/// next 12 ticks (past the field's next update) on the loaded layer and on the world never
/// saved. A save without the edit is the control.
#[test]
fn the_scent_after_a_load_is_the_scent_of_the_world_never_saved_after_a_terrain_edit() {
    let read = |w: &World, x: &Fauna| -> Vec<String> {
        let view = w.view();
        x.animals().iter().map(|b| format!("{} {:?}", b.id, x.scent.read(&view, b).map(|r| r.level.to_bits()))).collect()
    };
    for edit in [false, true] {
        let (mut w, mut f, mut a) = populated(5, Topology::Ring);
        for _ in 0..60 {
            tick(&mut w, &mut f, &mut a, 1);
        }
        assert!(under_way(&w, &a).iter().any(|k| k == "scent laid"), "fixture: scent laid");
        assert!(a.calls.is_empty(), "fixture: no calls in the air at the save");
        if edit {
            w.apply(WorldCommand::SetMaterial { x: 1, y: 4, z: 1, material: Material::Rock });
        }
        let (mut lw, mut lf, mut la) = load(&save(&w, &f, &a), 1);
        for t in 1..=12 {
            tick(&mut w, &mut f, &mut a, 1);
            tick(&mut lw, &mut lf, &mut la, 1);
            assert_eq!(read(&lw, &la), read(&w, &a), "edit {edit}: {t} ticks after the load the bodies smell otherwise than in the world never saved");
        }
    }
}

/// A saved value read back without its type: a named save's fields compared one by one.
#[derive(PartialEq, Debug)]
enum Saved {
    Leaf(String),
    Seq(Vec<Saved>),
    Map(Vec<(Saved, Saved)>),
}

impl<'de> serde::Deserialize<'de> for Saved {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Saved, D::Error> {
        use serde::de::{MapAccess, SeqAccess, Visitor};
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Saved;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("any saved value")
            }
            fn visit_bool<E>(self, v: bool) -> Result<Saved, E> { Ok(Saved::Leaf(format!("bool {v}"))) }
            fn visit_i64<E>(self, v: i64) -> Result<Saved, E> { Ok(Saved::Leaf(format!("int {v}"))) }
            fn visit_u64<E>(self, v: u64) -> Result<Saved, E> { Ok(Saved::Leaf(format!("int {v}"))) }
            fn visit_f32<E>(self, v: f32) -> Result<Saved, E> { Ok(Saved::Leaf(format!("f32 {:x}", v.to_bits()))) }
            fn visit_f64<E>(self, v: f64) -> Result<Saved, E> { Ok(Saved::Leaf(format!("f64 {:x}", v.to_bits()))) }
            fn visit_str<E>(self, v: &str) -> Result<Saved, E> { Ok(Saved::Leaf(format!("str {v}"))) }
            fn visit_bytes<E>(self, v: &[u8]) -> Result<Saved, E> { Ok(Saved::Leaf(format!("bytes {v:?}"))) }
            fn visit_none<E>(self) -> Result<Saved, E> { Ok(Saved::Leaf("none".into())) }
            fn visit_unit<E>(self) -> Result<Saved, E> { Ok(Saved::Leaf("unit".into())) }
            fn visit_some<D: serde::Deserializer<'de>>(self, d: D) -> Result<Saved, D::Error> { <Saved as serde::Deserialize>::deserialize(d) }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Saved, A::Error> {
                let mut out = Vec::new();
                while let Some(v) = a.next_element()? {
                    out.push(v);
                }
                Ok(Saved::Seq(out))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Saved, A::Error> {
                let mut out = Vec::new();
                while let Some(kv) = a.next_entry()? {
                    out.push(kv);
                }
                Ok(Saved::Map(out))
            }
        }
        d.deserialize_any(V)
    }
}

/// The named fields of a saved map, by name.
fn fields(saved: &Saved) -> BTreeMap<&str, &Saved> {
    let Saved::Map(entries) = saved else { panic!("a named save is a map: {saved:?}") };
    entries.iter().map(|(k, v)| match k {
        Saved::Leaf(name) => (name.strip_prefix("str ").expect("a field name"), v),
        other => panic!("a field name: {other:?}"),
    }).collect()
}

/// The first field an old save names that a newer save holds otherwise: the envelope's fields,
/// and the state's (`inner`) one by one. A field the newer writer added (one the old save does
/// not name) is not compared; every field the old one names must be there, the same.
fn old_field_differing(old: &[u8], now: &[u8], inner: &str) -> Option<String> {
    let read = |b: &[u8]| cubarium_voxel::statecodec::decode::<Saved>(b).expect("a named save reads");
    let (old, now) = (read(old), read(now));
    let (old, now) = (fields(&old), fields(&now));
    for (name, value) in &old {
        if *name != inner {
            if now.get(name) != Some(value) {
                return Some(format!("envelope {name}"));
            }
            continue;
        }
        let Some(state) = now.get(name) else { return Some(format!("{inner} (missing)")) };
        let (was, is) = (fields(value), fields(state));
        if let Some(field) = was.iter().find(|(k, v)| is.get(*k) != Some(*v)).map(|(k, _)| k) {
            return Some(format!("{inner}.{field}"));
        }
    }
    None
}

/// **An old save still loads and steps** (written by main at 38f4c22db, the code before
/// LOAD-EQUAL, through its own `World::save`, `snapshot::encode` and `Fauna::save`: the
/// populated ring scene, seed 5, 60 ticks; `testdata/load-equal-old-*.bin`). It carries no
/// scent levels, no call cooldowns, none of the state under way the package began saving and
/// no heuristic memory: it loads with those empty and steps 40 ticks without a panic. Its
/// world and plants are what this code's run of the same scene writes at tick 60 (the run
/// before a save is unchanged): the plants byte for byte, the world on every field the old
/// save names (SAVE-LAW added fields the old writer never wrote: the water's sleep history,
/// its cadence, the edit journal, an injected clock), so the only difference is what the old
/// save lacked: the first tick its animals part from the never-saved run is printed for the
/// report. Since REMAINS (flora schema 47) the old plants file is refused, and the old world
/// and animals load beside this run's plants.
#[test]
fn an_old_save_loads_with_the_new_state_empty_and_steps() {
    let unz = |b: &[u8]| cubarium_voxel::savefile::decompress(b).expect("decompresses").into_owned();
    let old: Bytes = (
        unz(include_bytes!("testdata/load-equal-old-world.bin")),
        unz(include_bytes!("testdata/load-equal-old-plants.bin")),
        unz(include_bytes!("testdata/load-equal-old-animals.bin")),
    );
    let (mut w, mut f, mut a) = populated(5, Topology::Ring);
    // The old save was written when still water's tolerance was 1e-4 cells of head, and a save
    // holds its config: the run it is compared with names that value, whatever the default is now.
    w.set_water_sleep(cubarium_voxel::WaterSleep { still_head_cells: 1e-4, ..w.config().water_sleep.clone() });
    for _ in 0..60 {
        tick(&mut w, &mut f, &mut a, 1);
    }
    let now = save(&w, &f, &a);
    assert_eq!(old_field_differing(&old.0, &now.0, "world"), None, "fixture: the old save's world is this run's at tick 60");
    // The plants: every part the old save names is this run's, except the config. TURF-FIX
    // (2026-12-02) replaced the per-foliage `transpiration_m3_per_s` by the per-ground
    // `transpiration_m_per_s`, so the saved config document differs by that knob and the two
    // saves cannot be equal byte for byte; the plants' own state at tick 60 still is.
    {
        let read = |b: &[u8]| cubarium_voxel::statecodec::decode::<Saved>(b).expect("a named save reads");
        let (was, is) = (read(&old.1), read(&now.1));
        let (was, is) = (fields(&was), fields(&is));
        let differing: Vec<&str> = was.iter().filter(|(k, v)| is.get(*k) != Some(*v)).map(|(k, _)| *k).collect();
        // REMAINS (2026-12-03): a body that died before tick 60 stays on the animal layer as its
        // remains instead of carrion on the plants', so this code's plants differ from the old
        // writer's by that carrion too.
        // And (flora schema 47) by the schema number its envelope names.
        assert!(differing.iter().all(|k| ["config", "flora", "schema"].contains(k)), "fixture: the old save's plants are this run's at tick 60, but for the config, the dead's carrion and the schema: {differing:?}");
    }
    // REMAINS (flora schema 47): the old plants file is refused by this build, by its schema,
    // with no conversion; the old world and animals load beside this run's plants at tick 60
    // (equal to the old ones but for the config and the dead's carrion, as checked above).
    let world = World::load(&old.0).expect("the old world loads");
    let refused = cubarium_voxel_flora::snapshot::decode_in_world(&old.1, &world).err().expect("the old plants are refused");
    assert!(format!("{refused:#}").contains("schema 46"), "refused by its schema: {refused:#}");
    let (mut lw, mut lf, mut la) = load(&(old.0.clone(), now.1.clone(), old.2.clone()), 1);
    let s = la.side();
    assert!(la.last_call.is_empty(), "no cooldowns in an old save");
    assert!(!under_way(&lw, &la).iter().any(|k| k == "scent laid"), "no scent levels in an old save");
    for (kind, empty) in [
        ("walk_targets", s.walk_targets.is_empty()),
        ("wading", s.wading.is_empty()),
        ("trapped", s.trapped.is_empty()),
        ("rove", s.rove.is_empty()),
        ("forage", s.forage.is_empty()),
        ("check_walks", s.check_walks.is_empty()),
        ("flushes", s.flushes.is_empty()),
        ("hatch_quests", s.hatch_quests.is_empty()),
    ] {
        assert!(empty, "an old save holds no {kind}");
    }
    assert!(!a.side().walk_targets.is_empty() && !a.side().rove.is_empty(), "fixture: the run never saved had walks under way");
    eprintln!("under way in the run never saved at the old save's tick: {:?}", under_way(&w, &a));
    let mut parted = None;
    for t in 1..=40 {
        tick(&mut lw, &mut lf, &mut la, 1);
        tick(&mut w, &mut f, &mut a, 1);
        if parted.is_none() && la.save() != a.save() {
            parted = Some(t);
        }
    }
    eprintln!("an old save's animals part from the run never saved {parted:?} ticks after the load");
}

/// **A body forced to its own step loads forced** (`Fauna::force_own`, a kind that holds no
/// value): three bodies forced at tick 50 (seed 5), saved, loaded; both runs step 30 ticks and
/// agree after each, and the loaded layer holds the three as forced.
#[test]
fn bodies_forced_to_their_own_step_load_forced_and_step_as_never_saved() {
    let (mut w, mut f, mut a) = populated(5, Topology::Ring);
    for _ in 0..50 {
        tick(&mut w, &mut f, &mut a, 1);
    }
    let ids: Vec<u64> = a.animals().iter().filter(|x| x.founder.is_some()).map(|x| x.id).take(3).collect();
    for &id in &ids {
        a.force_own(id, true);
    }
    let (mut lw, mut lf, mut la) = load(&save(&w, &f, &a), 1);
    for id in &ids {
        assert!(la.side().forced_own.get(id).is_some(), "body {id} loads forced to its own step");
    }
    for t in 1..=30 {
        tick(&mut w, &mut f, &mut a, 1);
        tick(&mut lw, &mut lf, &mut la, 1);
        assert!(save(&lw, &lf, &la) == save(&w, &f, &a), "{t} ticks after the load the world differs from the world never saved");
    }
}

/// **A decoded plant layer names the blooms the layer never saved names, before any step**
/// (the animals read the blooms on the first tick after a load; an unindexed cover names
/// every flower face its own bloom). Seeds 5 and 41, ring, saved at ticks 41 and 43: every
/// face in its flower phase has the same bloom on the decoded layer as on the running one,
/// and the running one has a bloom of several faces (so the check can fail).
#[test]
fn a_decoded_plant_layer_names_the_blooms_of_the_layer_never_saved() {
    for seed in [5u64, 41] {
        let (mut w, mut f, mut a) = populated(seed, Topology::Ring);
        for t in 1..=43 {
            tick(&mut w, &mut f, &mut a, 1);
            if t < 41 || t == 42 {
                continue;
            }
            let decoded = cubarium_voxel_flora::snapshot::decode_in_world(&cubarium_voxel_flora::snapshot::encode(&f), &w).expect("plants load");
            let (run, back) = (f.view().cover, decoded.view().cover);
            let faces: Vec<_> = run.flower_phase_in_slots().map(|(_, x)| x.face).collect();
            assert!(faces.iter().any(|&x| run.bloom_of(x) != x), "fixture {seed}, tick {t}: a bloom of several faces");
            for x in faces {
                assert_eq!(back.bloom_of(x), run.bloom_of(x), "seed {seed}, tick {t}: face {x:?}'s bloom after a decode");
            }
        }
    }
}

/// A snail dries on the bank. Flood a face outside the next few runs after its
/// dry map was warmed. Its next decision must use the same held map on both banks.
#[test]
fn load_equal_snail_on_a_newly_flooded_bank() {
    pool_of_eight();
    let mut serial = Vec::new();
    for threads in [1, 2, 8] {
        let mut world = crate::reflex_test_support::flat(Topology::Torus);
        let mut flora = crate::reflex_test_support::plants();
        let mut fauna = crate::reflex_test_support::snail(&world, 10, 12);
        let id = fauna.animals()[0].id;
        let mut cfg = (*fauna.config).clone();
        let am = cfg.founders[Founder::RippleSnail.index()].amphibious.as_mut().unwrap();
        am.water_wander_leg_m = 0.0;
        am.dry_ground_s = 1000.0;
        fauna.config = std::sync::Arc::new(cfg);
        {
            let mut a = fauna.body_mut(id);
            a.mobility.ashore = true;
            a.mobility.thirsty = true;
            a.mobility.dryness = 0.8;
        }
        drive(&mut fauna);
        crate::maps::water::warm(&mut fauna, &world.view(), &flora.view());
        world.apply(WorldCommand::AddWater { x: 13, y: 3, z: 12, volume_m3: world.config().voxel_volume() });
        let (other, mut plants, mut loaded) = load(&save(&world, &flora, &fauna), threads);
        for t in 1..=20 {
            fauna.step_with(&world, &mut flora, threads);
            loaded.step_with(&other, &mut plants, threads);
            let want = fauna.save();
            assert!(loaded.save() == want, "animal bytes differ at tick {t}, {threads} threads");
            if threads == 1 {
                serial.push(want);
            } else {
                assert!(serial[t - 1] == want, "water reader differs across threads at tick {t}");
            }
        }
    }
}
