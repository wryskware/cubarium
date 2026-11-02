//! CARE-COSTS: the healing floor (`fauna.predation.heal_reserve_floor`) and a lineage's own
//! healing cost (`fauna.founders.<f>.heal_cost`), through the public driver.
//!
//! The oracles are the rule as written (`step/maintenance.rs` `heal`), worked by hand:
//! - a body heals only from the reserve above `floor × reserve cap`; under it the wound waits,
//!   and once the reserve rises past it healing resumes at `wound_heal_per_s · DT`;
//! - a tick whose healing would cross the floor heals only what the reserve above it pays, at
//!   `heal_cost · body` a unit, and leaves the reserve on the floor;
//! - a floor the body stays clear of changes nothing: the bodies and the books equal the floor
//!   0 run's to the bit, and floor 0 is the old fold down to an empty reserve;
//! - a lineage's `heal_cost` override sets what its bodies pay; `None` pays the shared one.
//!
//! Small flat world, explicit knobs, a handful of ticks.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_fauna::ecs::{Body, IdIndex, RosterSync};
use cubarium_voxel_fauna::{Animal, Command as FaunaCommand, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel_flora::{Flora, FloraConfig};

/// A flat world `w × 6 × d` at 0.25 m: soil at y 1..=2, no day clock, no plants.
fn flat_world(w: u32, d: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width: w,
        height: 6,
        depth: d,
        voxel_m: 0.25,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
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

/// The shared cost `cost`, rate `rate`, floor `floor`; no lineage overrides.
fn config(rate: f64, cost: f64, floor: f64) -> FaunaConfig {
    let mut c = FaunaConfig::placeholder();
    c.predation.wound_heal_per_s = rate;
    c.predation.heal_cost = cost;
    c.predation.heal_reserve_floor = floor;
    for f in &mut c.founders {
        f.heal_cost = None;
    }
    c
}

fn introduce(fauna: &mut Fauna, world: &World, x: i64, z: u32, founder: Founder) -> u64 {
    assert!(
        fauna.apply(world, FaunaCommand::IntroduceFounder { x, z, founder, stores: StartingStores::FULL, heading_rad: 0.0 }),
        "introduction at ({x}, {z}) refused"
    );
    fauna.view().animals.iter().map(|a| a.id).max().unwrap()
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

/// The body's reserve cap, `reserve_cap · body` of its lineage.
fn cap_of(fauna: &Fauna, id: u64) -> f64 {
    let a = body_of(fauna, id);
    fauna.view().config.founder(a.founder.unwrap()).core.reserve_of(a.body)
}

/// One littershredder (`Founder::Blind`), wounded `wound`, its reserve at `fraction` of its
/// cap, no fuel and an empty stomach, so its healing is paid from the reserve alone and no
/// digestion tops the reserve up within the tick.
fn wounded(c: FaunaConfig, world: &World, wound: f64, fraction: f64) -> (Fauna, u64) {
    let mut fauna = Fauna::new(c);
    let id = introduce(&mut fauna, world, 2, 2, Founder::Blind);
    assert!(fauna.set_reserve_fraction(id, fraction));
    edit_body(&mut fauna, id, |a| {
        a.wound = wound;
        a.fuel = 0.0;
        a.fuel_energy = 0.0;
        a.stomach = Default::default();
    });
    (fauna, id)
}

/// Under the floor the wound waits (nothing healed, nothing paid), though the same body with
/// floor 0 heals; fed past the floor, it heals one full tick's worth.
#[test]
fn under_the_floor_a_wound_waits_and_heals_once_the_reserve_rises_past_it() {
    let (rate, cost, floor) = (0.02, 0.5, 0.5);
    let world = flat_world(8, 6);
    let mut flora = Flora::new(FloraConfig::default());

    let (mut open, oid) = wounded(config(rate, cost, 0.0), &world, 0.3, 0.3);
    open.step(&world, &mut flora);
    assert!(body_of(&open, oid).wound < 0.3, "floor 0: the same body heals at 0.3 of its cap");

    let (mut held, id) = wounded(config(rate, cost, floor), &world, 0.3, 0.3);
    for _ in 0..5 {
        held.step(&world, &mut flora);
    }
    assert_eq!(body_of(&held, id).wound, 0.3, "under the floor the wound waits");
    assert_eq!(held.view().ledger.respired_heal_out, 0.0, "nothing healed, nothing paid");
    assert_eq!(held.view().ledger.healed_by_founder[Founder::Blind.index()], 0.0);

    assert!(held.set_reserve_fraction(id, 1.0));
    let before = body_of(&held, id).wound;
    held.step(&world, &mut flora);
    let after = body_of(&held, id).wound;
    assert!((after - (before - rate * DT)).abs() < 1e-15, "fed past the floor it heals a full tick: {before} → {after}");
    assert!(held.view().ledger.respired_heal_out > 0.0, "and pays for it");
}

/// A tick whose healing would take the reserve under the floor heals only what the reserve
/// above it pays, at `cost · body` a unit, and leaves the reserve on the floor.
#[test]
fn a_tick_heals_down_to_the_floor_and_no_further() {
    // One tick's healing (rate · DT · cost · body) is many times the margin over the floor.
    let (rate, cost, floor, margin) = (10.0, 0.5, 0.5, 0.01);
    let world = flat_world(8, 6);
    let mut flora = Flora::new(FloraConfig::default());
    let (mut fauna, id) = wounded(config(rate, cost, floor), &world, 0.9, floor + margin);
    let cap = cap_of(&fauna, id);
    let body = body_of(&fauna, id).body;
    assert!(rate * DT * cost * body > 10.0 * margin * cap, "fixture: a full tick's healing crosses the floor");

    fauna.step(&world, &mut flora);
    let a = body_of(&fauna, id);
    let healed = 0.9 - a.wound;
    let paid = fauna.view().ledger.respired_heal_out;
    assert!(healed > 0.0 && healed < rate * DT, "healed part of a tick: {healed}");
    assert!((paid - healed * cost * a.body).abs() <= 1e-12 * paid, "paid {paid} for {healed} at cost · body");
    assert!(paid <= margin * cap * (1.0 + 1e-12), "paid {paid}: no more than the margin {}", margin * cap);
    assert!((a.reserve - floor * cap).abs() <= 1e-12 * cap, "the reserve rests on the floor: {} vs {}", a.reserve, floor * cap);

    // Next tick: at the floor, nothing more.
    fauna.step(&world, &mut flora);
    assert_eq!(fauna.view().ledger.respired_heal_out, paid, "on the floor it pays nothing more");
    assert_eq!(body_of(&fauna, id).wound, a.wound, "on the floor the wound waits");
}

/// A floor the body never nears changes nothing: after several ticks of healing from a full
/// reserve, the body and the books equal the floor 0 run's to the bit.
#[test]
fn a_floor_never_reached_leaves_the_floor_zero_run_unchanged_to_the_bit() {
    let world = flat_world(8, 6);
    let run = |floor: f64| {
        let mut flora = Flora::new(FloraConfig::default());
        let mut fauna = Fauna::new(config(0.02, 0.5, floor));
        let a = introduce(&mut fauna, &world, 1, 1, Founder::Blind);
        let b = introduce(&mut fauna, &world, 5, 4, Founder::Browser);
        edit_body(&mut fauna, a, |x| x.wound = 0.3);
        edit_body(&mut fauna, b, |x| x.wound = 0.2);
        for _ in 0..20 {
            fauna.step(&world, &mut flora);
        }
        let l = fauna.view().ledger;
        (format!("{:?}", fauna.view().animals), l.respired_heal_out.to_bits(), l.respired_out.to_bits(), l.heat_out.to_bits())
    };
    let open = run(0.0);
    assert!(open.1 != 0.0f64.to_bits(), "fixture: they healed");
    assert_eq!(run(0.25), open, "floor 0.25, never reached: the floor 0 run's bytes");
}

/// A lineage's own `heal_cost` sets what its bodies pay; a lineage without one pays the
/// shared `predation.heal_cost`.
#[test]
fn a_lineage_override_sets_its_own_healing_cost() {
    let (rate, shared, own) = (0.02, 0.5, 0.05);
    let world = flat_world(8, 6);
    let paid = |founder: Founder, over: Option<f64>| {
        let mut c = config(rate, shared, 0.0);
        c.founders[founder.index()].heal_cost = over;
        let mut flora = Flora::new(FloraConfig::default());
        let mut fauna = Fauna::new(c);
        let id = introduce(&mut fauna, &world, 2, 2, founder);
        edit_body(&mut fauna, id, |a| a.wound = 0.3);
        let body = body_of(&fauna, id).body;
        fauna.step(&world, &mut flora);
        let healed = 0.3 - body_of(&fauna, id).wound;
        (fauna.view().ledger.respired_heal_out, healed * body)
    };
    for founder in [Founder::Blind, Founder::Browser] {
        let (p_own, unit_own) = paid(founder, Some(own));
        assert!((p_own - own * unit_own).abs() <= 1e-12 * p_own, "{founder:?}: its own cost: {p_own} vs {}", own * unit_own);
        let (p_shared, unit_shared) = paid(founder, None);
        assert!((p_shared - shared * unit_shared).abs() <= 1e-12 * p_shared, "{founder:?}: the shared cost: {p_shared} vs {}", shared * unit_shared);
    }
}
