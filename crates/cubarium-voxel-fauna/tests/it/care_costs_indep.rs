//! CARE-COSTS, the independent pass: the healing floor (`fauna.predation.heal_reserve_floor`,
//! a fraction of the body's reserve cap) and a lineage's own healing cost
//! (`fauna.founders.<f>.heal_cost`), through the public driver and the parameter registry.
//!
//! Every expectation is worked by hand from the rule as Wrysk's call states it (design/
//! ecology-balance.md, "Meals, reserves, growth and healing"): healing pays `heal_cost · body` per unit
//! of wound, at most `wound_heal_per_s · DT` a tick, only from the reserve above
//! `floor · reserve_cap · body`; floor 0 heals down to an empty reserve.
//!
//! The fixture makes the arithmetic exact: upkeep and walking cost nothing, no fuel, an empty
//! stomach, a flat world without plants, and the littershredder's `reserve_cap` set to 0.3 so
//! a floor read against the body (`floor · body`) instead of the cap (`floor · 0.3 · body`)
//! lands somewhere else. Healing is then the tick's only respiration.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_fauna::ecs::{Body, IdIndex, RosterSync};
use cubarium_voxel_fauna::{Animal, Command as FaunaCommand, Fauna, FaunaConfig, Founder, StartingStores, registry};
use cubarium_voxel_flora::{Flora, FloraConfig};

/// The littershredder's reserve cap in these tests, far from 1 so cap·body ≠ body.
const CAP: f64 = 0.3;

fn flat_world() -> World {
    let (w, d) = (8u32, 6u32);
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

/// Shared cost `shared`, rate `rate`, floor `floor`; free upkeep and walking for every lineage;
/// the littershredder's cap `CAP`; no lineage overrides (tests add their own).
fn config(rate: f64, shared: f64, floor: f64) -> FaunaConfig {
    let mut c = FaunaConfig::placeholder();
    c.predation.wound_heal_per_s = rate;
    c.predation.heal_cost = shared;
    c.predation.heal_reserve_floor = floor;
    for f in &mut c.founders {
        f.heal_cost = None;
        f.core.maintenance_per_s = 0.0;
        f.motor_respiration_per_s = 0.0;
    }
    c.founders[Founder::Blind.index()].core.reserve_cap = CAP;
    c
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

/// A body of `founder` at (`x`, `z`), wounded `wound`, its reserve at `fraction` of its cap,
/// no fuel and an empty stomach.
fn add_wounded(fauna: &mut Fauna, world: &World, x: i64, z: u32, founder: Founder, wound: f64, fraction: f64) -> u64 {
    assert!(
        fauna.apply(world, FaunaCommand::IntroduceFounder { x, z, founder, stores: StartingStores::FULL, heading_rad: 0.0 }),
        "introduction at ({x}, {z}) refused"
    );
    let id = fauna.view().animals.iter().map(|a| a.id).max().unwrap();
    assert!(fauna.set_reserve_fraction(id, fraction));
    edit_body(fauna, id, |a| {
        a.wound = wound;
        a.fuel = 0.0;
        a.fuel_energy = 0.0;
        a.stomach = Default::default();
    });
    id
}

/// The heal respiration, all respiration and heat booked so far.
fn books(fauna: &Fauna) -> (f64, f64, f64) {
    let l = &fauna.view().ledger;
    (l.respired_heal_out, l.respired_out, l.heat_out)
}

fn organic(a: &Animal) -> f64 {
    a.fuel + a.reserve + a.body
}

fn energy(a: &Animal) -> f64 {
    a.fuel_energy + a.energy
}

fn close(x: f64, y: f64, rel: f64) -> bool {
    (x - y).abs() <= rel * x.abs().max(y.abs()).max(1e-300)
}

/// The floor's whole state sequence, for the shared cost and for a lineage's own cost:
/// 1. under the floor (0.35 of the cap, floor 0.4) the wound waits for several ticks and
///    nothing is paid;
/// 2. fed to 0.5 of the cap, one tick heals exactly what the 0.1 · cap above the floor pays,
///    `0.1 · 0.3 · body / (cost · body)` = `0.03 / cost`, though a full tick's healing is far
///    larger, and the reserve lands on `0.4 · 0.3 · body`;
/// 3. on the floor it waits again;
/// and that tick's organic and energy leave the body as exactly the heal respiration and heat.
///
/// A floor read as `floor · body` would hold the body at 0.5 · cap (= 0.15 body, under 0.4 body)
/// and heal nothing; a floor ignored would heal 0.15 / cost; a limiter priced at the shared
/// cost while the lineage pays its own would heal 0.06 instead of 0.6.
#[test]
fn the_floor_holds_a_wound_releases_exactly_the_reserve_above_it_and_holds_again() {
    let (rate, shared, floor, wound) = (100.0, 0.5, 0.4, 0.9);
    let world = flat_world();
    for (own, cost) in [(None, shared), (Some(0.05), 0.05)] {
        let mut c = config(rate, shared, floor);
        c.founders[Founder::Blind.index()].heal_cost = own;
        let mut fauna = Fauna::new(c);
        let mut flora = Flora::new(FloraConfig::default());
        let id = add_wounded(&mut fauna, &world, 2, 2, Founder::Blind, wound, 0.35);
        let body = body_of(&fauna, id).body;
        let expected = (0.5 - floor) * CAP / cost;
        assert!(rate * DT > 2.0 * expected && wound > expected, "fixture: a full tick would cross the floor");

        // 1. Under the floor.
        for _ in 0..3 {
            fauna.step(&world, &mut flora);
        }
        let a = body_of(&fauna, id);
        assert_eq!(a.wound, wound, "{own:?}: under the floor the wound waits");
        assert_eq!(fauna.view().ledger.respired_heal_out, 0.0, "{own:?}: nothing paid under the floor");
        assert!(close(a.reserve, 0.35 * CAP * body, 1e-12), "fixture: the reserve held still ({} vs {})", a.reserve, 0.35 * CAP * body);

        // 2. Fed past the floor: one tick releases the margin, no more.
        assert!(fauna.set_reserve_fraction(id, 0.5));
        let before = body_of(&fauna, id);
        let l0 = books(&fauna);
        fauna.step(&world, &mut flora);
        let after = body_of(&fauna, id);
        let l1 = books(&fauna);
        let healed = before.wound - after.wound;
        let paid = l1.0 - l0.0;
        assert!(close(healed, expected, 1e-9), "{own:?}: healed {healed}, by hand {expected}");
        assert!(close(after.reserve, floor * CAP * body, 1e-9), "{own:?}: the reserve lands on the floor: {} vs {}", after.reserve, floor * CAP * body);
        assert!(close(paid, healed * cost * body, 1e-9), "{own:?}: paid {paid} at {cost} · body for {healed}");
        assert_eq!(after.body, before.body, "{own:?}: the structure pays nothing");
        // Sources and sinks: nothing created, the cost leaves as respiration and heat.
        assert!(close(organic(&before) - organic(&after), paid, 1e-9), "{own:?}: stores lost {} vs respired {paid}", organic(&before) - organic(&after));
        assert!(close(l1.1 - l0.1, paid, 1e-9), "{own:?}: healing is the tick's only respiration");
        let heat = l1.2 - l0.2;
        assert!(heat > 0.0 && close(heat, energy(&before) - energy(&after), 1e-9), "{own:?}: heat {heat} vs energy lost {}", energy(&before) - energy(&after));

        // 3. On the floor it waits again.
        for _ in 0..2 {
            fauna.step(&world, &mut flora);
        }
        assert_eq!(body_of(&fauna, id).wound, after.wound, "{own:?}: on the floor the wound waits");
        assert_eq!(fauna.view().ledger.respired_heal_out, l1.0, "{own:?}: on the floor nothing more is paid");
    }
}

/// Floor 0 is the old rule: a lean body heals as far as its whole reserve pays, down to
/// empty. 0.05 of the cap at cost 0.5 heals `0.05 · 0.3 / 0.5` = 0.03 and empties the reserve
/// without touching the structure. A zero floor read as "use some default floor" heals nothing.
#[test]
fn floor_zero_heals_down_to_an_empty_reserve() {
    let (rate, cost) = (10.0, 0.5);
    let world = flat_world();
    let mut fauna = Fauna::new(config(rate, cost, 0.0));
    let mut flora = Flora::new(FloraConfig::default());
    let id = add_wounded(&mut fauna, &world, 2, 2, Founder::Blind, 0.9, 0.05);
    let before = body_of(&fauna, id);
    fauna.step(&world, &mut flora);
    let after = body_of(&fauna, id);
    let expected = 0.05 * CAP / cost;
    assert!(rate * DT > 2.0 * expected, "fixture: the reserve, not the rate, limits");
    assert!(close(before.wound - after.wound, expected, 1e-9), "healed {} vs {expected}", before.wound - after.wound);
    assert!(after.reserve <= 1e-9 * CAP * before.body, "the reserve is spent to empty: {}", after.reserve);
    assert!(close(after.body, before.body, 1e-12), "the structure is not spent: {} → {}", before.body, after.body);
    assert!(close(fauna.view().ledger.respired_heal_out, expected * cost * before.body, 1e-9));
}

/// One world, two lineages healing in the same tick from full reserves, the rate (not the
/// reserve) limiting: each body's stores drop by `rate · DT · cost · body` at its own
/// lineage's cost. Run with the override on the littershredder and then on the frondgrazer:
/// an override read for the wrong lineage, or for every lineage, prices one body wrong.
#[test]
fn a_lineage_override_is_paid_by_that_lineage_alone() {
    let (rate, shared, own) = (0.02, 0.5, 0.05);
    let world = flat_world();
    let step = rate * DT;
    for overridden in [Founder::Blind, Founder::Browser] {
        let mut c = config(rate, shared, 0.25);
        c.founders[overridden.index()].heal_cost = Some(own);
        let mut fauna = Fauna::new(c);
        let mut flora = Flora::new(FloraConfig::default());
        let a = add_wounded(&mut fauna, &world, 1, 1, Founder::Blind, 0.3, 1.0);
        let b = add_wounded(&mut fauna, &world, 5, 4, Founder::Browser, 0.3, 1.0);
        let before = [body_of(&fauna, a), body_of(&fauna, b)];
        fauna.step(&world, &mut flora);
        let after = [body_of(&fauna, a), body_of(&fauna, b)];
        let mut total = 0.0;
        for k in 0..2 {
            let founder = before[k].founder.unwrap();
            let cost = if founder == overridden { own } else { shared };
            assert!(close(before[k].wound - after[k].wound, step, 1e-12), "{founder:?}: a full tick's healing");
            let want = step * cost * before[k].body;
            let lost = organic(&before[k]) - organic(&after[k]);
            assert!(close(lost, want, 1e-9), "override on {overridden:?}: {founder:?} paid {lost}, at its cost {cost} {want}");
            total += want;
        }
        assert!(close(fauna.view().ledger.respired_heal_out, total, 1e-9), "override on {overridden:?}: the books");
    }
}

/// The keys through the registry the app loads configs with (`apply_table` over the default
/// config): an old `[fauna]` table without them keeps the defaults; the new keys set exactly
/// their own fields (a littershredder override reaches neither the capgnawer nor the colony,
/// which take the littershredder's value only as their preset, and shows in the params dump);
/// and in the preset itself the capgnawer and the colony carry the littershredder's cost.
#[test]
fn the_new_keys_load_dump_and_default_by_field() {
    let base = FaunaConfig::default();
    let blind = base.founder(Founder::Blind).heal_cost;
    assert!(blind.is_some(), "the littershredder carries its own cost in the preset");
    assert_eq!(base.founder(Founder::Capgnawer).heal_cost, blind, "the capgnawer inherits the littershredder's preset cost");
    assert_eq!(base.founder(Founder::Colony).heal_cost, blind, "the colony inherits the littershredder's preset cost");

    let old: toml::Table = toml::from_str("[predation]\nwound_heal_per_s = 1e-4\n[founders.littershredder]\ngive_up_fraction = 0.3\n").unwrap();
    let mut c = base.clone();
    registry().apply_table(&mut c, &old).expect("an old table loads");
    assert_eq!(c.predation.heal_reserve_floor, base.predation.heal_reserve_floor, "an old config keeps the default floor");
    assert_eq!(c.predation.heal_cost, base.predation.heal_cost);
    for f in Founder::ALL {
        assert_eq!(c.founder(f).heal_cost, base.founder(f).heal_cost, "{f:?}: an old config keeps the default cost");
    }

    let new: toml::Table = toml::from_str("[predation]\nheal_reserve_floor = 0.4\n[founders.littershredder]\nheal_cost = 0.123\n").unwrap();
    let mut c = base.clone();
    registry().apply_table(&mut c, &new).expect("the new keys load");
    assert_eq!(c.predation.heal_reserve_floor, 0.4);
    assert_eq!(c.predation.heal_cost, base.predation.heal_cost, "the shared cost is untouched");
    assert_eq!(c.founder(Founder::Blind).heal_cost, Some(0.123));
    for f in Founder::ALL.into_iter().filter(|f| *f != Founder::Blind) {
        assert_eq!(c.founder(f).heal_cost, base.founder(f).heal_cost, "{f:?}: the littershredder's override stays its own");
    }
    let dump = registry().dump(&c).expect("dump");
    let line = |path: &str| dump.iter().find(|l| l.path == path).map(|l| l.value.clone());
    assert_eq!(line("fauna.predation.heal_reserve_floor").as_deref(), Some("0.4"));
    assert_eq!(line("fauna.founders.littershredder.heal_cost").as_deref(), Some("0.123"));
}
