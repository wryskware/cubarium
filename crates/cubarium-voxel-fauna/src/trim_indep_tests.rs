//! **FAUNA-TRIM, independent pass: the trims change nothing an animal senses, decides or does.**
//!
//! - **Item 3, the lanes' order.** A lane visits exactly the listed bodies in ascending id
//!   order, then the pending spawns in ascending id order; the oracle is a hand-kept model of
//!   which bodies live, never the store's own answer. The bodies' entities are moved out of id
//!   order first (some to another archetype, bodies taken off by command so the table
//!   swap-removes, a body lifted and put back so its new entity lands last with a low id); then
//!   in one tick a lane removes a body and spawns, the next sets the lowest and highest bodies
//!   aside and spawns again, the next puts them back. After the barrier the spawns are bodies;
//!   a body lifted earlier and restored re-enters below them. On the new path and on the old.
//! - **Items 1 and 2 on a live world, tick by tick.** A plain with a pond, a rock wall under a
//!   latticevine in leaf and fruit, lanternberries in fruit; grazers, seedporters, a
//!   lanternjaw, ripple-snails and bellwings foraging and drinking; the plants on a spread
//!   clock (so the forage index is patched, not only rebuilt, and the world's water moves);
//!   the terrain dug beside the pond, the pond filled and drained, a new pond dug and filled,
//!   rocks set before vine faces. The old paths and the new ones, at 1 and 4 threads, must save
//!   the same animals and plants on every tick (and, with `profile`, the fine clocks on).
//!
//! Mounted in `step` for the predation fixture. No tuned number or hash is asserted.

#[path = "predation_fixture.rs"]
#[allow(dead_code)]
mod fixture;

use crate::ecs::IdIndex;
use crate::{Command, Fauna, Founder, Pose, StartingStores, State, Trim};
use cubarium_voxel::{Command as WorldCommand, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, Face, FaceDir, Flora, FloraConfig, Site, Species as Plant, SpurPhase, VineSeed};
use fixture::*;
use std::collections::BTreeSet;
use std::sync::atomic::Ordering;

fn old(trim: Trim, on: bool) {
    crate::OLD_PATHS[trim as usize].store(on, Ordering::Relaxed);
}

// ------------------------------------------------------------------ item 3: the lanes' order

/// Moves a body's entity to an archetype of its own (the table order then is not id order).
#[derive(bevy_ecs::component::Component)]
struct Elsewhere;

fn lane_ids(cx: &crate::live::Cx<'_>) -> Vec<u64> {
    cx.animals.iter().map(|a| a.id).collect()
}

/// Ascending `live`, then `pending` (already ascending, every id above `live`'s).
fn expect(live: &BTreeSet<u64>, pending: &[u64]) -> Vec<u64> {
    live.iter().copied().chain(pending.iter().copied()).collect()
}

/// The ids the body query iterates, in its order.
fn table_order(f: &mut Fauna) -> Vec<u64> {
    let w = f.ecs_mut();
    let mut q = w.query::<&crate::ecs::AnimalId>();
    q.iter(w).map(|a| a.0).collect()
}

/// **The id-order law through births, deaths, lifts, set-asides and pending spawns.**
#[test]
fn every_lane_visits_exactly_the_live_bodies_in_ascending_id_order() {
    for old_order in [false, true] {
        old(Trim::Order, old_order);
        let path = if old_order { "old path" } else { "new path" };
        let world = clock_off(17);
        let mut f = Fauna::new(crate::FaunaConfig::default());
        // Fourteen bodies, two per column pair, each on its own column so that a removal by
        // column takes exactly one.
        let mut cols = Vec::new();
        for k in 0..14i64 {
            let (x, z) = (2 + 3 * k, 2 + (k % 3) as u32 * 3);
            let founder = [Founder::Browser, Founder::RippleSnail][k as usize % 2];
            assert!(f.apply(&world, Command::IntroduceFounder { x, z, founder, stores: StartingStores::FULL, heading_rad: 0.0 }), "{path}: fixture body {k}");
            cols.push((f.animals().last().expect("introduced").id, x, z));
        }
        f.settle();
        let ids: Vec<u64> = cols.iter().map(|c| c.0).collect();
        assert!(ids.windows(2).all(|w| w[0] < w[1]), "fixture: ids rise with introduction");
        let mut live: BTreeSet<u64> = ids.iter().copied().collect();
        // Entities out of id order: every third to another archetype; two bodies taken off by
        // command (the table swap-removes); one lifted and put back (a new entity, last in its
        // table, with a low id); one lifted and held.
        for &id in ids.iter().filter(|&&id| id % 3 == 1) {
            let e = f.ecs().resource::<IdIndex>().get(id).expect("an entity");
            f.ecs_mut().entity_mut(e).insert(Elsewhere);
        }
        for k in [0usize, 9] {
            let (id, x, z) = cols[k];
            assert!(f.apply(&world, Command::Remove { x, z }), "{path}: body {id} taken off");
            live.remove(&id);
        }
        f.settle();
        let lifted_back = f.lift_body(ids[3]).expect("fixture: a body lifted");
        assert_eq!(f.restore(lifted_back), ids[3], "fixture: put back with its id");
        let held = f.lift_body(ids[6]).expect("fixture: a body lifted and held");
        live.remove(&ids[6]);
        f.settle();
        assert_eq!(f.animals().iter().map(|a| a.id).collect::<BTreeSet<_>>(), live, "{path}: fixture: the roster is the model");
        let order = table_order(&mut f);
        assert_ne!(order, live.iter().copied().collect::<Vec<_>>(), "{path}: fixture: the table is not in id order");

        let (lo, hi) = (*live.first().expect("bodies"), *live.last().expect("bodies"));
        let dead = ids[5];
        let spawns = f.with_bodies(|core, b| {
            // Lane 1: the bodies; a death; a birth (a pending spawn at the tail).
            let s1 = b.lane(core, |cx| {
                assert_eq!(lane_ids(cx), expect(&live, &[]), "{path}: lane 1's bodies");
                let k = cx.animals.index_of(dead).expect("the body that dies");
                let mut n = cx.animals.remove(k);
                n.id = cx.ledger.births;
                cx.ledger_mut().births += 1;
                cx.insert(n);
                n.id
            });
            live.remove(&dead);
            assert!(s1 > hi, "{path}: fixture: a spawn's id is above every body's");
            // Lane 2: the dead body gone, the spawn at the tail; the lowest and highest set
            // aside; a second spawn.
            let (aside, s2) = b.lane(core, |cx| {
                assert_eq!(lane_ids(cx), expect(&live, &[s1]), "{path}: lane 2's bodies");
                let aside = cx.animals.set_aside(&|a: &crate::Animal| a.id == lo || a.id == hi);
                let mut n = *cx.animal_by_id(s1).expect("the spawn");
                n.id = cx.ledger.births;
                cx.ledger_mut().births += 1;
                cx.insert(n);
                (aside, n.id)
            });
            assert_eq!(aside.iter().map(|a| a.id).collect::<Vec<_>>(), vec![lo, hi], "{path}: the bodies set aside, id order");
            core.anchored_aside = aside.clone();
            let mut without = live.clone();
            without.remove(&lo);
            without.remove(&hi);
            // Lane 3: without them; then they come back.
            b.lane(core, |cx| {
                assert_eq!(lane_ids(cx), expect(&without, &[s1, s2]), "{path}: lane 3's bodies, two set aside");
                cx.animals.put_back(aside);
            });
            core.anchored_aside.clear();
            // Lane 4: every body back in its place.
            b.lane(core, |cx| assert_eq!(lane_ids(cx), expect(&live, &[s1, s2]), "{path}: lane 4's bodies, the set-aside back"));
            [s1, s2]
        });
        f.settle();
        live.extend(spawns);
        f.with_bodies(|core, b| b.lane(core, |cx| assert_eq!(lane_ids(cx), expect(&live, &[]), "{path}: after the barrier: the spawns are bodies")));
        // A body lifted before the births re-enters below them.
        assert_eq!(f.restore(held), ids[6], "fixture: the held body put back");
        live.insert(ids[6]);
        f.settle();
        f.with_bodies(|core, b| b.lane(core, |cx| assert_eq!(lane_ids(cx), expect(&live, &[]), "{path}: a restored body in its id's place")));
    }
    old(Trim::Order, false);
}

// ------------------------------------------------------------------ items 1 and 2: a live world

const WALL_X: u32 = 34;
const WALL_TOP: u32 = SURFACE_Y + 5;

/// The plain, taller, watered, with a pond and a rock wall under a latticevine.
fn world() -> World {
    let mut w = plain_of_height(cubarium_voxel::weather::DayClock { start_hour: 12.0, ..Default::default() }, 606, 12);
    let c = w.config().clone();
    let m = cubarium_voxel::Materials::DEFAULT;
    let fc = m.field_capacity(Material::Soil) * m.pore_capacity(Material::Soil) * c.voxel_volume();
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            for y in 1..=SURFACE_Y {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc });
            }
        }
        for y in SURFACE_Y + 1..=WALL_TOP {
            w.apply(WorldCommand::SetMaterial { x: i64::from(WALL_X), y, z, material: Material::Rock });
        }
    }
    for x in 18..24 {
        for z in 7..11 {
            w.apply(WorldCommand::SetMaterial { x, y: SURFACE_Y, z, material: Material::Air });
            w.apply(WorldCommand::AddWater { x, y: SURFACE_Y, z, volume_m3: 0.8 * c.voxel_volume() });
        }
    }
    w
}

fn flora(world: &World) -> Flora {
    let mut c = FloraConfig { step_every: 10, plant_slices: 5, plant_slice_tile: 4, ..FloraConfig::default() };
    c.lanternberry.fruit_per_s = 1e-3;
    c.lanternberry.fruit_cap = 2e-3;
    c.lanternberry.fruit_drop_s = 1e9;
    c.lanternberry.flower_s = 0.0;
    c.lanternberry.fruit_rest_s = 0.0;
    let mut flora = Flora::new(c);
    for (x, z) in [(2i64, 6u32), (12, 3), (28, 6), (30, 1), (44, 9)] {
        let wood = flora.config().species(Plant::Lanternberry).wood_max;
        assert!(flora.apply(world, FloraCommand::Seed { x, z, species: Plant::Lanternberry, wood }), "fixture: a lanternberry at {x}");
    }
    let first = Face::new(WALL_X, SURFACE_Y + 1, 0, FaceDir::NegX);
    let vine = flora.seed_vine(world, VineSeed { root: Site { x: WALL_X - 1, y: SURFACE_Y, z: 0 }, first, reserve: 100.0, lineage: None }).expect("fixture: a vine");
    let mut faces = vec![first];
    for z in 0..world.config().depth {
        for y in SURFACE_Y + 1..=WALL_TOP {
            let f = Face::new(WALL_X, y, z, FaceDir::NegX);
            if f != first && flora.cover_face(world, vine, f, if (y + z) % 4 == 0 { 0.0 } else { 0.9 }) {
                faces.push(f);
            }
        }
    }
    for (k, &f) in faces.iter().enumerate() {
        if k % 3 == 0 {
            let _ = flora.set_spur(f, SpurPhase::Fruit, 1e-3);
        }
    }
    flora
}

fn fauna(world: &World) -> Fauna {
    let mut config = crate::rhythm::fixed_config();
    for f in Founder::ALL {
        config.founders[f.index()].active = crate::Activity::Always;
    }
    config.perception.remote_hz = f64::from(crate::TICK_HZ);
    let mut fauna = Fauna::new(config);
    let hungry = StartingStores { body: 1.0, reserve: 0.4 };
    for (founder, x, z) in [
        (Founder::Browser, 3, 2),
        (Founder::Browser, 30, 9),
        (Founder::Seedporter, 31, 4),
        (Founder::Seedporter, 29, 8),
        (Founder::Seedporter, 10, 5),
        (Founder::Lanternjaw, 40, 8),
        (Founder::RippleSnail, 17, 8),
        (Founder::RippleSnail, 25, 10),
        (Founder::RippleSnail, 21, 4),
    ] {
        assert!(fauna.apply(world, Command::IntroduceFounder { x, z, founder, stores: hungry, heading_rad: 0.0 }), "fixture: {founder:?}");
    }
    for (x, z) in [(1.0, 1.5), (7.5, 2.0), (8.0, 0.5)] {
        assert!(fauna.apply(world, Command::IntroduceAloft { pose: Pose { x, z, heading_rad: 0.0, y_m: SURFACE_M + 0.4 }, founder: Founder::Bellwing, stores: hungry }));
    }
    let ids: Vec<(u64, Founder)> = fauna.animals().iter().map(|a| (a.id, a.founder.expect("a founder"))).collect();
    let teachers = fauna.config().teachers;
    for (id, founder) in ids {
        assert!(fauna.set_controller(id, crate::controller::heuristic(founder, teachers)));
        let mut a = animal_mut(&mut fauna, id);
        a.state = State::Walking;
        a.rest = None;
        a.eating = true;
        a.still_ticks = 0;
    }
    fauna
}

/// The terrain and water edits on tick `t` (the same in every arm).
fn edit(w: &mut World, t: usize) {
    let v = w.config().voxel_volume();
    match t {
        // A channel dug from the pond's east side: water runs into it.
        30 => {
            for x in 24..28 {
                w.apply(WorldCommand::SetMaterial { x, y: SURFACE_Y, z: 8, material: Material::Air });
            }
        }
        // The pond's middle filled with soil: the water body cut in two.
        50 => {
            for z in 7..11 {
                for x in 20..22 {
                    w.apply(WorldCommand::SetMaterial { x, y: SURFACE_Y, z, material: Material::Soil });
                }
            }
        }
        // Rocks before a run of vine faces (they go at their slice's step).
        60 => {
            for z in 3..8 {
                for y in SURFACE_Y + 1..=WALL_TOP {
                    w.apply(WorldCommand::SetMaterial { x: i64::from(WALL_X - 1), y, z, material: Material::Rock });
                }
            }
        }
        // The west half drained at once.
        75 => {
            for z in 7..11 {
                for x in 18..20 {
                    w.apply(WorldCommand::RemoveWater { x, y: SURFACE_Y, z, volume_m3: v });
                }
            }
        }
        // A new pond dug and filled far off.
        90 => {
            for x in 4..7 {
                for z in 8..11 {
                    w.apply(WorldCommand::SetMaterial { x, y: SURFACE_Y, z, material: Material::Air });
                    w.apply(WorldCommand::AddWater { x, y: SURFACE_Y, z, volume_m3: 0.9 * v });
                }
            }
        }
        _ => {}
    }
}

struct Arm {
    world: World,
    flora: Flora,
    fauna: Fauna,
    maps_old: bool,
    order_old: bool,
    fine: bool,
}

impl Arm {
    fn new(maps_old: bool, order_old: bool, fine: bool) -> Arm {
        let world = world();
        let flora = flora(&world);
        let fauna = fauna(&world);
        Arm { world, flora, fauna, maps_old, order_old, fine }
    }

    fn tick(&mut self, t: usize, threads: usize) -> (Vec<u8>, Vec<u8>) {
        old(Trim::Maps, self.maps_old);
        old(Trim::Order, self.order_old);
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::set_fine(self.fine);
        let _ = self.fine;
        edit(&mut self.world, t);
        self.world.step();
        self.flora.step_clocked(&mut self.world, 1);
        self.fauna.step_with(&self.world, &mut self.flora, threads);
        (self.fauna.save(), cubarium_voxel_flora::snapshot::encode(&self.flora))
    }
}

/// **The old paths and the new step the same dug, drained and grazed world on every tick**, at
/// 1 and 4 threads; with `profile`, a third arm with the fine clocks on.
#[test]
fn a_dug_drained_and_grazed_world_steps_the_same_on_old_and_new_paths_every_tick() {
    const TICKS: usize = 120;
    for threads in [1usize, 4] {
        let mut arms = vec![Arm::new(true, true, false), Arm::new(false, false, false)];
        if cfg!(feature = "profile") {
            arms.push(Arm::new(false, false, true));
        }
        let start = (arms[0].fauna.save(), cubarium_voxel_flora::snapshot::encode(&arms[0].flora));
        let mut last = start.clone();
        for t in 0..TICKS {
            let saves: Vec<(Vec<u8>, Vec<u8>)> = arms.iter_mut().map(|a| a.tick(t, threads)).collect();
            for (k, s) in saves.iter().enumerate().skip(1) {
                assert!(s.0 == saves[0].0, "{threads} thread(s), tick {t}: arm {k}'s animals differ from the old paths'");
                assert!(s.1 == saves[0].1, "{threads} thread(s), tick {t}: arm {k}'s plants differ from the old paths'");
            }
            last = saves.into_iter().next().expect("arms");
        }
        old(Trim::Maps, false);
        old(Trim::Order, false);
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::set_fine(false);
        // Not two idle worlds agreeing: the animals and plants moved, the forage index was
        // patched (not only built), the water map held.
        assert!(last.0 != start.0 && last.1 != start.1, "{threads}: fixture: the world changed");
        let core = arms[1].fauna.core();
        assert!(core.maps.forage.plant_patches > 0, "{threads}: fixture: the forage index was patched ({} builds)", core.maps.forage.plant_builds);
        assert!(core.maps.water.0.is_some(), "{threads}: fixture: the water map was built");
        eprintln!("{threads} thread(s): forage builds {}, patches {}", core.maps.forage.plant_builds, core.maps.forage.plant_patches);
    }
}
