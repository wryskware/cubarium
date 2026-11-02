//! ECS-A-TESTS: the animals' ECS home (ECS-S1b, `design/fauna-ecs-plan-2026-10-19.md` §1, §5),
//! through the owner's public drivers, `ecs`'s public items and the snapshot.
//!
//! The oracles are the plan's rules, not today's output:
//! - after the barrier the roster and the body components hold the same bodies, every entity
//!   listed, and `IdIndex` is the roster's ids in order with no entity outside it;
//! - entities are spawned and despawned only at the barrier (or between ticks); a body a stage
//!   removes mid-tick keeps its entity, unlisted, until then;
//! - `DerefMut` gathers the components first when they are ahead;
//! - heal's folds (hand-worked below): `healed = min(wound, wound_heal_per_s · DT)`, cut to
//!   what the reserve can pay at `heal_cost · body` a unit; the respiration it pays booked as
//!   heal, its energy as heat, its healing by lineage; nothing for a starving body or one set
//!   aside (an anchored colony);
//! - one thread and N threads, and save → load → step against step, give the same bytes.
//!
//! Small flat worlds, explicit knobs, a few ticks to a couple of hundred.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_fauna::colony::ColonyStart;
use cubarium_voxel_fauna::ecs::{AnimalId, Body, IdIndex, Listed, RosterSync, bodies_of};
use cubarium_voxel_fauna::larva::LarvaHost;
use cubarium_voxel_fauna::{
    Animal, Command as FaunaCommand, Fauna, FaunaConfig, Founder, StartingStores,
};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species as Plant};

/// A flat world `w × 6 × d` at 0.25 m: soil at y 1..=2, no day clock.
fn flat_world(w: u32, d: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width: w,
        height: 6,
        depth: d,
        voxel_m: 0.25,
        day: cubarium_voxel::weather::DayClock {
            mode: cubarium_voxel::weather::DayMode::Off,
            ..Default::default()
        },
        ..VoxelConfig::default()
    });
    for z in 0..d {
        for x in 0..w {
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// Knock column `(x, z)`'s soil out, so a body standing there has no support.
/// The terrain takes a body: its support face covered (J-DIG-BUILD: a body whose support is
/// dug out falls to the floor below instead, so a covered face is the terrain's removal now).
fn dig_out(world: &mut World, x: u32, z: u32) {
    world.apply(WorldCommand::SetMaterial { x: i64::from(x), y: 3, z, material: Material::Soil });
}

/// Introduce one founder on column `(x, z)` and return its id (ids only rise: the newest).
fn introduce(fauna: &mut Fauna, world: &World, x: i64, z: u32, founder: Founder, stores: StartingStores) -> u64 {
    assert!(
        fauna.apply(world, FaunaCommand::IntroduceFounder { x, z, founder, stores, heading_rad: 0.0 }),
        "introduction at ({x}, {z}) refused"
    );
    fauna.view().animals.iter().map(|a| a.id).max().unwrap()
}

/// Set a body's wound the way a component-mode stage would: write its `Body` component, mark
/// the components ahead, and let the barrier gather it into the roster.
fn wound_body(fauna: &mut Fauna, id: u64, wound: f64) {
    edit_body(fauna, id, |a| a.wound = wound);
    assert_eq!(fauna.view().animal(id).unwrap().wound, wound, "setup: the wound reached the roster");
}

fn edit_body(fauna: &mut Fauna, id: u64, edit: impl FnOnce(&mut Animal)) {
    fauna.settle();
    let world = fauna.ecs_mut();
    let e = world.resource::<IdIndex>().get(id).expect("the body has an entity");
    edit(&mut world.get_mut::<Body>(e).unwrap().0);
    *world.resource_mut::<RosterSync>() = RosterSync::ComponentsAhead;
    fauna.settle();
}

fn body_of(fauna: &Fauna, id: u64) -> Animal {
    *fauna.view().animal(id).expect("alive")
}

/// The end-of-tick invariant, checked independently of `Fauna::bodies_agree`: `IdIndex` is
/// strictly increasing and equal to the roster's ids; there is no entity outside it; every
/// entity is listed, its `AnimalId` is its index id and its body's id, and its body is its
/// roster row to the bit (`Debug` prints floats round-trip exact, and `-0.0` apart).
fn assert_agree(fauna: &mut Fauna, when: &str) {
    let rows: Vec<Animal> = fauna.view().animals.to_vec();
    let ids: Vec<u64> = rows.iter().map(|a| a.id).collect();
    assert_eq!(*fauna.ecs().resource::<RosterSync>(), RosterSync::Fresh, "{when}: barrier leaves Fresh");
    let index: Vec<u64> = fauna.ecs().resource::<IdIndex>().entries().iter().map(|e| e.0).collect();
    assert!(index.windows(2).all(|w| w[0] < w[1]), "{when}: IdIndex not strictly sorted: {index:?}");
    assert_eq!(index, ids, "{when}: IdIndex is the roster's ids");
    let world = fauna.ecs_mut();
    let entities = world.query::<&AnimalId>().iter(world).count();
    assert_eq!(entities, ids.len(), "{when}: an entity outside the roster");
    let bodies = bodies_of(world);
    assert_eq!(bodies.len(), rows.len(), "{when}: body count");
    for ((id, b, listed), a) in bodies.iter().zip(&rows) {
        assert!(*listed, "{when}: body {id} unlisted after the barrier");
        assert_eq!(*id, a.id, "{when}: entity order");
        assert_eq!(b.id, *id, "{when}: entity {id} holds body {}", b.id);
        assert_eq!(format!("{b:?}"), format!("{a:?}"), "{when}: body {id} differs from its roster row");
    }
}

fn heal_config(rate: f64, cost: f64) -> FaunaConfig {
    let mut c = FaunaConfig::placeholder();
    c.predation.wound_heal_per_s = rate;
    c.predation.heal_cost = cost;
    // These folds are the shared cost's, down to an empty reserve: no lineage override and no
    // healing floor (CARE-COSTS's, tested in heal_floor.rs).
    c.predation.heal_reserve_floor = 0.0;
    for f in &mut c.founders {
        f.heal_cost = None;
    }
    c
}

/// Heal's folds, hand-worked against an unwounded twin over `begin_tick` (the clock,
/// terrain and maintenance, heal among them). Body A's wound exceeds one tick's healing, so
/// it heals `rate · DT`; body B's (another lineage) is below it, so it heals its whole wound.
/// Each pays `healed · heal_cost · body` out of its stores: that is the heal respiration, the
/// stores' energy that left is the heat, and each lineage's healing is booked to it alone.
/// The twin differs only in the wounds, so the difference between the two isolates heal.
#[test]
fn heal_folds_match_a_hand_worked_tick() {
    let (rate, cost) = (0.02, 0.5);
    let world = flat_world(8, 6);
    let run = |wounds: [f64; 2]| {
        let mut fauna = Fauna::new(heal_config(rate, cost));
        let a = introduce(&mut fauna, &world, 1, 1, Founder::Blind, StartingStores::FULL);
        let b = introduce(&mut fauna, &world, 5, 4, Founder::Browser, StartingStores::FULL);
        wound_body(&mut fauna, a, wounds[0]);
        wound_body(&mut fauna, b, wounds[1]);
        let before = [body_of(&fauna, a), body_of(&fauna, b)];
        let mut flora = Flora::new(FloraConfig::default());
        let _tick = fauna.begin_tick(&world, &mut flora);
        let after = [body_of(&fauna, a), body_of(&fauna, b)];
        (fauna, before, after)
    };
    let step = rate * DT;
    let (wa, wb) = (0.3, 0.4 * step);
    let (hurt, before, after) = run([wa, wb]);
    let (twin, _, twin_after) = run([0.0, 0.0]);
    let l = hurt.view().ledger;
    let lt = twin.view().ledger;

    let healed = [step, wb];
    for k in 0..2 {
        assert!((after[k].wound - (before[k].wound - healed[k])).abs() < 1e-15, "body {k}: wound {} → {}", before[k].wound, after[k].wound);
    }
    assert_eq!(after[1].wound, 0.0, "a wound under one tick's healing closes");
    assert_eq!(twin_after[0].wound, 0.0);

    let paid: f64 = (0..2).map(|k| healed[k] * cost * before[k].body).sum();
    let rel = |x: f64, y: f64| (x - y).abs() / y.abs().max(1e-300);
    assert!(rel(l.respired_heal_out, paid) < 1e-12, "heal respiration {} vs {paid}", l.respired_heal_out);
    assert_eq!(lt.respired_heal_out, 0.0, "nothing to heal, nothing paid");
    assert!(rel(l.healed_by_founder[Founder::Blind.index()], healed[0]) < 1e-12);
    assert!(rel(l.healed_by_founder[Founder::Browser.index()], healed[1]) < 1e-12, "each lineage books its own healing");
    assert_eq!(lt.healed_by_founder.iter().sum::<f64>(), 0.0);

    // Sources and sinks: the organic matter and energy that left the stores are the extra
    // respiration and heat booked, body for body.
    let organic = |a: &Animal| a.fuel + a.reserve + a.body;
    let energy = |a: &Animal| a.fuel_energy + a.energy;
    let left_o: f64 = (0..2).map(|k| organic(&twin_after[k]) - organic(&after[k])).sum();
    let left_e: f64 = (0..2).map(|k| energy(&twin_after[k]) - energy(&after[k])).sum();
    assert!(left_e > 0.0, "the healing cost energy");
    assert!(rel(l.respired_out - lt.respired_out, left_o) < 1e-9, "respired {} vs stores {left_o}", l.respired_out - lt.respired_out);
    assert!(rel(l.respired_out - lt.respired_out, paid) < 1e-9);
    assert!(rel(l.heat_out - lt.heat_out, left_e) < 1e-9, "heat {} vs stores {left_e}", l.heat_out - lt.heat_out);
}

/// A body that arrives with no reserve heals only as far as the reserve its tick gave it can
/// pay (less than a full tick's healing), and an edit through `&mut Fauna` between ticks — its
/// reserve restored — is what the next tick's heal reads, though the body's component still
/// holds the lean body: it heals the full `wound_heal_per_s · DT`.
#[test]
fn a_lean_body_heals_fully_only_after_a_deref_mut_edit_feeds_it() {
    let rate = 0.02;
    let world = flat_world(8, 6);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(heal_config(rate, 0.5));
    let id = introduce(&mut fauna, &world, 2, 2, Founder::Blind, StartingStores { body: 1.0, reserve: 0.0 });
    wound_body(&mut fauna, id, 0.3);
    let a = body_of(&fauna, id);
    assert!(a.reserve == 0.0 && a.fuel == 0.0, "setup: no reserve, no fuel ({}, {})", a.reserve, a.fuel);

    fauna.step(&world, &mut flora);
    let lean = 0.3 - body_of(&fauna, id).wound;
    assert!(lean >= 0.0 && lean < 0.5 * rate * DT, "a lean body heals at most what its reserve pays: {lean}");
    assert_agree(&mut fauna, "after the lean tick");

    let before = body_of(&fauna, id).wound;
    assert!(fauna.set_reserve_fraction(id, 1.0));
    fauna.step(&world, &mut flora);
    let w = body_of(&fauna, id).wound;
    assert!((w - (before - rate * DT)).abs() < 1e-15, "the fed body heals one full tick's worth: {before} → {w}");
    assert_agree(&mut fauna, "after the fed tick");
}

/// `DerefMut` with the components ahead gathers them before handing out the roster: a body
/// a component-mode stage wrote is not lost under a roster write to another body.
#[test]
fn deref_mut_gathers_components_that_are_ahead() {
    let world = flat_world(8, 6);
    let mut fauna = Fauna::new(FaunaConfig::placeholder());
    let a = introduce(&mut fauna, &world, 1, 1, Founder::Blind, StartingStores::FULL);
    let b = introduce(&mut fauna, &world, 5, 4, Founder::Blind, StartingStores::FULL);
    fauna.settle();
    let b_reserve = body_of(&fauna, b).reserve;

    let ecs = fauna.ecs_mut();
    let e = ecs.resource::<IdIndex>().get(a).unwrap();
    ecs.get_mut::<Body>(e).unwrap().0.wound = 0.25;
    *ecs.resource_mut::<RosterSync>() = RosterSync::ComponentsAhead;

    assert!(fauna.set_reserve_fraction(b, 0.5), "a body write between ticks (a lane)");
    assert_eq!(*fauna.ecs().resource::<RosterSync>(), RosterSync::Fresh, "the roster is current after a lane (ECS-S8b)");
    assert_eq!(body_of(&fauna, a).wound, 0.25, "the component write was gathered first");
    fauna.settle();
    assert_agree(&mut fauna, "after the barrier");
    assert_eq!(body_of(&fauna, a).wound, 0.25);
    assert!(body_of(&fauna, b).reserve < b_reserve, "the roster write kept");
}

/// A body the terrain removes during `begin_tick` keeps its entity, unlisted and still in
/// `IdIndex`, until the barrier at `finish_tick`, which despawns it; the others stay listed.
#[test]
fn a_body_removed_mid_tick_keeps_its_entity_until_the_barrier() {
    let mut world = flat_world(8, 6);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(FaunaConfig::placeholder());
    let ids = [(1, 1), (3, 3), (6, 4)].map(|(x, z)| introduce(&mut fauna, &world, x, z, Founder::Blind, StartingStores::FULL));
    fauna.step(&world, &mut flora);
    assert_agree(&mut fauna, "before");
    dig_out(&mut world, 3, 3);

    let tick = fauna.begin_tick(&world, &mut flora);
    assert!(fauna.view().animal(ids[1]).is_none(), "setup: the terrain removed the middle body");
    let index = fauna.ecs().resource::<IdIndex>().clone();
    assert_eq!(index.entries().iter().map(|e| e.0).collect::<Vec<_>>(), ids.to_vec(), "no despawn before the barrier");
    let world_ecs = fauna.ecs_mut();
    assert_eq!(world_ecs.query::<&AnimalId>().iter(world_ecs).count(), 3);
    for (k, &id) in ids.iter().enumerate() {
        let listed = world_ecs.get::<Listed>(index.get(id).unwrap()).unwrap().0;
        assert_eq!(listed, k != 1, "body {id} listed only while in the roster");
    }

    fauna.read_tick(&tick, &world, &flora, None, 1);
    fauna.finish_tick(tick, &world, &mut flora);
    assert!(fauna.ecs().resource::<IdIndex>().get(ids[1]).is_none(), "the barrier despawned it");
    assert_agree(&mut fauna, "after the barrier");
}

/// Across ticks with introductions and a host removal between ticks, a terrain removal and
/// lifespan deaths inside them, the roster and the components agree after every tick and
/// `IdIndex` is the live set. Deaths and removals despawn entities from the middle of bevy's
/// table (swap-remove), so a sync that followed table order instead of id order would mix
/// bodies up.
#[test]
fn roster_components_and_index_agree_across_introductions_deaths_and_removals() {
    let mut world = flat_world(12, 8);
    let mut flora = Flora::new(FloraConfig::default());
    let mut config = heal_config(0.02, 0.5);
    // Explicit test setting: the blind lineage lives about a second, so it dies in the run.
    config.founders[Founder::Blind.index()].core.lifespan_median_s = 1.0;
    let mut fauna = Fauna::new(config);
    let mut short = Vec::new();
    let mut long = Vec::new();
    for (x, z) in [(1, 1), (4, 2), (7, 3)] {
        short.push(introduce(&mut fauna, &world, x, z, Founder::Blind, StartingStores::FULL));
    }
    for (x, z) in [(2, 5), (5, 6), (9, 5), (10, 1)] {
        long.push(introduce(&mut fauna, &world, x, z, Founder::Browser, StartingStores::FULL));
    }
    for (k, &id) in long.iter().enumerate() {
        wound_body(&mut fauna, id, 0.1 * (k + 1) as f64);
    }
    for t in 0..40 {
        match t {
            5 => long.push(introduce(&mut fauna, &world, 6, 7, Founder::Browser, StartingStores::FULL)),
            10 => {
                let (x, z) = (body_of(&fauna, long[1]).site.x, body_of(&fauna, long[1]).site.z);
                assert!(fauna.apply(&world, FaunaCommand::Remove { x: i64::from(x), z }), "host removal");
            }
            15 => {
                let a = body_of(&fauna, long[2]);
                dig_out(&mut world, a.site.x, a.site.z);
            }
            _ => {}
        }
        fauna.step(&world, &mut flora);
        assert_agree(&mut fauna, &format!("tick {t}"));
    }
    let alive = |id: &u64| fauna.view().animal(*id).is_some();
    assert!(short.iter().all(|id| !alive(id)), "setup: the short-lived bodies died");
    assert!(!alive(&long[1]) && !alive(&long[2]), "setup: the removals happened");
    assert!(alive(&long[0]) && alive(&long[3]) && alive(&long[4]), "the rest live on");
}

/// Save → load → step equals step, and so does a clone: taken right after a `&mut Fauna`
/// edit, when the roster is ahead of the components, so the copies are built from the roster
/// and the original must scatter the edit before its next heal.
///
/// Compared as state (the serde document, whose maps compare by key, and every body), not as
/// snapshot bytes: hash-map fields (`percepts`) encode in insertion-history order, so a loaded
/// layer re-saves the same state in other bytes.
#[test]
fn save_load_and_clone_step_like_the_original() {
    let world = flat_world(8, 6);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(heal_config(0.02, 0.5));
    let ids = [(1, 1), (4, 3), (6, 5)].map(|(x, z)| introduce(&mut fauna, &world, x, z, Founder::Blind, StartingStores::FULL));
    wound_body(&mut fauna, ids[0], 0.4);
    wound_body(&mut fauna, ids[2], 0.2);
    for _ in 0..5 {
        fauna.step(&world, &mut flora);
    }
    assert!(fauna.set_reserve_fraction(ids[2], 0.3));
    let mut loaded = Fauna::load(&fauna.save()).expect("loads");
    let mut cloned = fauna.clone();
    let (mut flora_l, mut flora_c) = (flora.clone(), flora.clone());
    let healed0 = fauna.view().ledger.healed_by_founder[Founder::Blind.index()];
    for _ in 0..20 {
        fauna.step(&world, &mut flora);
        loaded.step(&world, &mut flora_l);
        cloned.step(&world, &mut flora_c);
    }
    assert!(fauna.view().ledger.healed_by_founder[Founder::Blind.index()] > healed0, "heal ran");
    let state = |f: &Fauna| serde_json::to_value(f).expect("serializes");
    let bodies = |f: &Fauna| format!("{:?}", f.view().animals);
    assert!(state(&loaded) == state(&fauna), "save → load → step differs from step");
    assert_eq!(bodies(&loaded), bodies(&fauna), "save → load → step: bodies");
    assert!(state(&cloned) == state(&fauna), "clone → step differs from step");
    assert_eq!(bodies(&cloned), bodies(&fauna), "clone → step: bodies");
    assert_agree(&mut loaded, "loaded");
    assert_agree(&mut cloned, "cloned");
}

/// One thread and four give the same animal layer, byte for byte, with wounded bodies so the
/// component-mode heal (`par_iter_mut` past one thread) runs every tick.
#[test]
fn one_thread_equals_four_with_wounded_bodies() {
    let world = flat_world(16, 12);
    let run = |threads: usize| {
        let mut flora = Flora::new(FloraConfig::default());
        let mut fauna = Fauna::new(heal_config(0.02, 0.5));
        let mut ids = Vec::new();
        for k in 0..10u32 {
            let founder = if k % 2 == 0 { Founder::Blind } else { Founder::Browser };
            ids.push(introduce(&mut fauna, &world, i64::from(1 + (k * 3) % 15), 1 + (k * 5) % 11, founder, StartingStores::FULL));
        }
        for (k, &id) in ids.iter().enumerate() {
            wound_body(&mut fauna, id, 0.9 - 0.08 * k as f64);
        }
        for _ in 0..200 {
            fauna.step_with(&world, &mut flora, threads);
        }
        assert_agree(&mut fauna, &format!("{threads} threads"));
        let healed: f64 = fauna.view().ledger.healed_by_founder.iter().sum();
        (fauna.save(), healed)
    };
    let (one, healed1) = run(1);
    let (four, healed4) = run(4);
    assert!(healed1 > 0.0, "heal ran");
    assert_eq!(healed1.to_bits(), healed4.to_bits());
    assert!(one == four, "one thread and four differ");
}

/// An anchored colony is set aside for the shared phases: its entity stays, unlisted, and
/// heal skips it — no healing, respiration or heat booked for it — while a free body beside it
/// heals in the same pass. Both are listed and agree after the barrier.
#[test]
fn an_anchored_body_set_aside_is_not_healed() {
    let mut world = World::empty(VoxelConfig { width: 40, height: 64, depth: 16, voxel_m: 0.25, ..VoxelConfig::default() });
    for z in 0..16 {
        for x in 0..40 {
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    let mut fc = FloraConfig::default();
    fc.vaulttree.fruit_per_s = 0.0;
    fc.vaulttree.fruit_cap = 0.0;
    let mut flora = Flora::new(fc);
    let wood = flora.config().species(Plant::Vaulttree).wood_max;
    assert!(flora.apply(&world, FloraCommand::Seed { x: 20, z: 8, species: Plant::Vaulttree, wood }));
    let host = LarvaHost::Stand(flora.view().stands[0].id);
    let mut config = FaunaConfig::default();
    config.colony.attack_m2_per_h = 0.0;
    config.colony.worker_death_per_s = 0.0;
    config.colony.sap_workers_per_m2 = 0.0;
    config.colony.swarm_per_h = 0.0;
    config.predation.wound_heal_per_s = 0.02;
    config.predation.heal_cost = 0.5;
    let start = ColonyStart { workers: config.colony.world_found_workers, pool_workers: 0.0 };
    let mut fauna = Fauna::new(config);
    let colony = fauna.introduce_colony(&world, &flora, host, start).expect("a colony on the crowned tree");
    let free = introduce(&mut fauna, &world, 5, 4, Founder::Browser, StartingStores::FULL);
    assert!(body_of(&fauna, colony).anchor.is_some(), "setup: the colony is anchored");
    // Wounded, with a reserve to pay for healing, so only being set aside keeps heal off it.
    edit_body(&mut fauna, colony, |a| {
        a.wound = 0.3;
        a.reserve = a.reserve.max(a.body);
    });
    assert!(body_of(&fauna, colony).reserve > 0.0 && body_of(&fauna, colony).body > 0.0);
    wound_body(&mut fauna, free, 0.3);
    let free_body = body_of(&fauna, free).body;

    fauna.step(&world, &mut flora);
    let l = fauna.view().ledger;
    assert_eq!(body_of(&fauna, colony).wound, 0.3, "the set-aside colony is not healed");
    assert_eq!(l.healed_by_founder[Founder::Colony.index()], 0.0, "no healing booked for it");
    let step = 0.02 * DT;
    assert!((body_of(&fauna, free).wound - (0.3 - step)).abs() < 1e-15, "the free body healed");
    let paid = step * 0.5 * free_body;
    assert!((l.respired_heal_out - paid).abs() <= 1e-12 * paid, "only the free body's healing paid: {} vs {paid}", l.respired_heal_out);
    assert_agree(&mut fauna, "after the barrier");
}
