//! LANDING-PROVISIONS-TESTS (independent of the implementer's session test): the dev spawn edit
//! through the public `Session` API. A spawn with no count lands `fauna.settlement.landing.party`
//! colonists; each landing brings its own party's `provisions_days` of meat into the colony's
//! one store, once. The meat per colonist-day follows the rule (the colonist's
//! `maintenance_per_s × body_max × DayClock::day_s ÷ yield_by_food[Carrion]`), with the upkeep
//! rate, the yield, the meat item's size and a 45-minute day set here.

use std::time::Duration;

use colony::query::{ColonyReply, EditReply};
use cubarium_observatory::Command;
use cubarium_session::{Prepared, Session, SessionOptions, SimParams};
use cubarium_voxel::{Config, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Food, Founder};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::colony;
use serde_json::{Value, json};

const DAY_MIN: f64 = 45.0;
const MAINT: f64 = 1e-4;
const MEAT_YIELD: f64 = 0.5;
const MEAT_ITEM: f64 = 0.25;
const DAYS: f64 = 1.25;

fn plain() -> World {
    let mut config = Config { width: 32, height: 16, depth: 12, voxel_m: 0.25, ..Default::default() };
    config.day.mode = cubarium_voxel::weather::DayMode::Off;
    config.day.length_min = DAY_MIN;
    let mut world = World::empty(config);
    for z in 0..12 {
        for x in 0..32 {
            world.apply(cubarium_voxel::Command::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    world
}

/// The fauna config with a landing party of `party`, and the meat a landing's colonist brings
/// (organic units), worked from the rule.
fn config(party: u32) -> (FaunaConfig, f64) {
    let mut c = FaunaConfig::default();
    let k = &mut c.settlement;
    k.landing.party = party;
    k.landing.provisions_days = DAYS;
    k.store_organic = 1e6;
    k.units.meat = MEAT_ITEM;
    let p = &mut c.founders[Founder::Colonist.index()];
    p.core.maintenance_per_s = MAINT;
    p.yield_by_food[Food::Carrion.index()] = MEAT_YIELD;
    let each = MAINT * p.core.body_max * DAY_MIN * 60.0 * DAYS / MEAT_YIELD;
    (c, each)
}

fn session(c: FaunaConfig) -> Session {
    let world = plain();
    let mut fauna = Fauna::new(c);
    colony::install(&mut fauna).unwrap();
    fauna.ecs_mut().insert_resource(colony::Geometry::new(world.config()));
    let exec = SimParams { threads: 1, ..Default::default() };
    let session = Session::new(SessionOptions { feed: false, exec: exec.clone(), ..Default::default() });
    session.install(Prepared { world, flora: Flora::new(FloraConfig::default()), fauna, label: "landing provisions indep".into(), exec });
    session.command(Command::Pause);
    session.query("colony", &Value::Null).unwrap();
    session
}

fn spawn(s: &Session, n: Option<u32>) -> EditReply {
    let mut op = json!({"op": "spawn", "at": [2.0, 0.5, 2.0]});
    if let Some(n) = n {
        op["n"] = json!(n);
    }
    serde_json::from_value(s.edit(&json!({ "colony": op }), Duration::from_secs(5)).unwrap()).unwrap()
}

fn colony(s: &Session) -> ColonyReply {
    serde_json::from_value(s.query("colony", &Value::Null).unwrap()).unwrap()
}

/// The meat items in the colony's one store.
fn stored_meat(c: &ColonyReply) -> f64 {
    assert_eq!(c.stores.len(), 1, "one store: {:?}", c.stores);
    c.stores[0].lots.iter().filter(|l| l.item == colony::Item::Meat).map(|l| l.items).sum()
}

fn close(want: f64, got: f64) -> bool {
    (want - got).abs() <= 1e-9 * want.abs().max(1.0)
}

/// **Requirements 1 and 2, party knob 2.** A spawn with no count lands 2 colonists and its
/// store holds 2 colonists' meat; a second spawn of 3 into that store adds 3 colonists' meat,
/// once (5 in all, one store). Rejects a party fixed at 3, provisions sized for the whole
/// colony on the second landing (7), or added twice for it (8).
#[test]
fn a_landing_with_no_count_brings_the_party_knob_and_a_second_landing_adds_its_own_meals_once() {
    let (c, each) = config(2);
    let s = session(c);
    let first = spawn(&s, None);
    assert!(first.ok, "{first:?}");
    assert_eq!(first.count, 2, "the party knob's count");
    let row = colony(&s);
    assert_eq!(row.colonists.len(), 2);
    let want = 2.0 * each / MEAT_ITEM;
    assert!(close(want, stored_meat(&row)), "the first landing's meat: {} items, want {want}", stored_meat(&row));

    let second = spawn(&s, Some(3));
    assert!(second.ok && second.count == 3, "{second:?}");
    let row = colony(&s);
    assert_eq!(row.colonists.len(), 5);
    let want = 5.0 * each / MEAT_ITEM;
    assert!(close(want, stored_meat(&row)), "after the second landing: {} items, want {want} (two parties' meals, once each)", stored_meat(&row));
    s.close();
}

/// **Requirement 1, party knob 5.** A spawn with no count lands 5 colonists, with 5 colonists'
/// meat in its store.
#[test]
fn a_landing_with_no_count_brings_a_party_of_five_when_the_knob_says_five() {
    let (c, each) = config(5);
    let s = session(c);
    let landed = spawn(&s, None);
    assert!(landed.ok, "{landed:?}");
    assert_eq!(landed.count, 5, "the party knob's count");
    let row = colony(&s);
    assert_eq!(row.colonists.len(), 5);
    let want = 5.0 * each / MEAT_ITEM;
    assert!(close(want, stored_meat(&row)), "{} items, want {want}", stored_meat(&row));
    s.close();
}
