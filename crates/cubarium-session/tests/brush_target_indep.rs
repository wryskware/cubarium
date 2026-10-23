//! BRUSH-TARGET-TESTS: independent tests for "the brush's verb comes from the target only".
//! Expectations come from the brief's requirements, not from the implementation's output:
//!
//! 1. `jobs_at` / `paint` offer **fell** on a standing stand whose species does not carry the
//!    role flag `SpeciesConfig::ground_cover`, whatever the colony's state (no colonist, full
//!    store); the flag decides, never the species' name.
//! 2. **Gather** stays target-only, on a ground cover too.
//! 3. Assignment keeps its output gate: an order a full store cannot take is never taken while
//!    the store is full (but is with room, the positive control), and an order painted before
//!    any colonist exists is taken once one arrives.
//!
//! Through the public `Session` API on a tiny hand-built world, paused and stepped by ticks.

use std::time::{Duration, Instant};

use colony::query::{ColonyReply, DesignationRow, EditReply, JobsAtReply};
use cubarium_observatory::Command;
use cubarium_session::{Prepared, Session, SessionOptions, SimParams};
use cubarium_voxel::{Config, Material, World};
use cubarium_voxel_fauna::{Fauna, Founder, Placed, Spot};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, PlantStage, Site, Species};
use cubarium_voxel_sim::colony;
use serde_json::{Value, json};

const W: u32 = 32;
const H: u32 = 16;
const D: u32 = 12;
const VOXEL_M: f64 = 0.25;
/// Where the fixtures' store sits (metres; the soil's top face is y 0.5).
const STORE_AT: [f64; 3] = [1.625, 0.5, 1.625];
/// The tick bound for "assignment takes an open order": far beyond what one free colonist a few
/// cells away needs (one 5-tick poll here when measured, 2026-10-22; the bound is 24 polls).
/// The positive controls below must succeed inside it; the negative arms are watched for it.
const TAKE_BOUND: u32 = 120;
const POLL: u32 = 5;

fn plain() -> World {
    let mut config = Config { width: W, height: H, depth: D, voxel_m: VOXEL_M, ..Default::default() };
    config.day.mode = cubarium_voxel::weather::DayMode::Off;
    let mut world = World::empty(config);
    for z in 0..D {
        for x in 0..W {
            world.apply(cubarium_voxel::Command::SetMaterial { x: x.into(), y: 1, z, material: Material::Soil });
        }
    }
    world
}

fn session_with(cfg: FloraConfig, setup: impl FnOnce(&mut World, &mut Flora, &mut Fauna)) -> Session {
    let mut world = plain();
    let mut flora = Flora::new(cfg);
    let mut fauna = Fauna::new(Default::default());
    colony::install(&mut fauna).unwrap();
    fauna.ecs_mut().insert_resource(colony::Geometry::new(world.config()));
    setup(&mut world, &mut flora, &mut fauna);
    let exec = SimParams { threads: 1, ..Default::default() };
    let session = Session::new(SessionOptions { feed: false, exec: exec.clone(), ..Default::default() });
    session.install(Prepared { world, flora, fauna, label: "brush target indep".into(), exec });
    session.command(Command::Pause);
    session.query("colony", &Value::Null).unwrap();
    session
}

fn site(x: u32, z: u32) -> Site {
    Site { x, y: 1, z }
}

fn colonist(world: &World, flora: &Flora, fauna: &mut Fauna, x: u32, z: u32) {
    let Placed::Body { id, .. } = fauna.place_body(world, flora, Founder::Colonist, Spot::Face(site(x, z)), Default::default()).unwrap() else {
        panic!("fixture: a colonist at ({x}, {z})")
    };
    colony::make_colonist(fauna, id).unwrap();
}

fn plant(world: &mut World, flora: &mut Flora, species: Species, x: u32, z: u32) -> u64 {
    flora.place_plant(world, species, site(x, z), PlantStage::Mature).unwrap();
    flora.view().stand_at(site(x, z)).expect("fixture: a stand").id
}

fn jobs_at(s: &Session, cell: [i64; 3]) -> (Value, Value) {
    let r: JobsAtReply = serde_json::from_value(s.query("jobs_at", &json!({"cell": cell, "animal": -1})).unwrap()).unwrap();
    (serde_json::to_value(r.target).unwrap(), serde_json::to_value(&r.jobs).unwrap())
}

fn edit(s: &Session, op: Value) -> EditReply {
    serde_json::from_value(s.edit(&json!({ "colony": op }), Duration::from_secs(5)).unwrap()).unwrap()
}

fn colony_reply(s: &Session) -> ColonyReply {
    serde_json::from_value(s.query("colony", &Value::Null).unwrap()).unwrap()
}

fn step(s: &Session, n: u32) {
    let target = s.status().tick + u64::from(n);
    s.command(Command::Step(n));
    let deadline = Instant::now() + Duration::from_secs(30);
    while s.status().tick < target {
        assert!(Instant::now() < deadline, "stepping {n} ticks never reached tick {target}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// An order is taken when a colonist holds it (claimed, `by`) or it is already done (gone).
fn taken(row: Option<&DesignationRow>) -> bool {
    row.is_none_or(|d| d.status != "open" || d.by.is_some())
}

fn row(c: &ColonyReply, id: u64) -> Option<&DesignationRow> {
    c.designations.iter().find(|d| d.id == id)
}

/// Steps up to `bound` ticks in `POLL`-tick slices; the tick count at which order `id` was
/// first taken, if it was.
fn ticks_until_taken(s: &Session, id: u64, bound: u32) -> Option<u32> {
    let mut stepped = 0;
    while stepped < bound {
        step(s, POLL);
        stepped += POLL;
        if taken(row(&colony_reply(s), id)) {
            return Some(stepped);
        }
    }
    None
}

/// Requirements 1 + 2: **the role flag decides, never the name.** A config that clears
/// springturf's flag makes springturf fellable; one that sets the flag on the vaulttree (a
/// tree) makes it a ground cover that offers no fell, yet still offers gather on the dead wood
/// it holds. No colonist and no store exist, so the colony's state cannot be what decides.
#[test]
fn fell_follows_the_ground_cover_flag_not_the_species_name() {
    let mut cfg = FloraConfig::default();
    assert!(cfg.species(Species::Springturf).ground_cover && !cfg.species(Species::Vaulttree).ground_cover, "fixture: the default roles");
    cfg.species_mut(Species::Springturf).ground_cover = false;
    cfg.species_mut(Species::Vaulttree).ground_cover = true;
    let (mut turf, mut tree) = (0, 0);
    let s = session_with(cfg, |world, flora, _| {
        turf = plant(world, flora, Species::Springturf, 6, 4);
        tree = plant(world, flora, Species::Vaulttree, 12, 4);
        let wood = Deposit { kind: DepositKind::DeadWood, organic: 1.0, mineral: 0.01, energy: 1.0 };
        assert!(flora.deposit_recycled(site(12, 4), wood), "fixture: dead wood at the flagged tree");
        assert!(flora.view().stand_at(site(12, 4)).is_some_and(|st| st.id == tree), "fixture: the tree still stands");
    });
    assert!(colony_reply(&s).colonists.is_empty() && colony_reply(&s).stores.is_empty(), "fixture: no colonist, no store");

    assert_eq!(jobs_at(&s, [6, 1, 4]), (json!("stand"), json!(["fell"])), "springturf without the flag: fell");
    assert_eq!(jobs_at(&s, [12, 1, 4]), (json!("stand"), json!(["gather"])), "a tree carrying the flag: gather only, no fell");

    // One stroke over both stands: exactly one fell order, the unflagged springturf's.
    let painted = edit(&s, json!({"op":"paint","kind":"fell","at":[[6,1,4],[12,1,4]],"radius":0.0,"animals":[],"instant":true}));
    assert!(painted.ok && painted.count == 1, "one fell order, for the stand without the flag: {painted:?}");
    let c = colony_reply(&s);
    assert_eq!(c.designations.len(), 1);
    let at = c.designations[0].at.expect("a fell order has a place");
    assert_eq!(c.designations[0].kind, "fell");
    assert!((at[0] / VOXEL_M - 6.5).abs() < 1.0 && (at[2] / VOXEL_M - 4.5).abs() < 1.0, "the order is at the springturf (6, 4): {at:?}");

    // The flagged tree is gather's target whatever the flag.
    let gather = edit(&s, json!({"op":"paint","kind":"gather","at":[[12,1,4]],"radius":0.0,"animals":[],"instant":true}));
    assert!(gather.ok && gather.count == 1, "gather on a ground cover holding wood: {gather:?}");
    s.close();
}

/// Requirement 3: **assignment keeps the store gate.** The same fell order, painted by the
/// brush in both arms, is taken by the free colonist when the store has room (the positive
/// control that makes the bound meaningful) and is never taken over that whole bound when the
/// store is full: it stays an open order (or carries a blocked reason), unclaimed.
#[test]
fn a_full_store_keeps_its_fell_order_untaken_while_a_store_with_room_gets_it_taken() {
    for room in [100.0, 0.0] {
        let mut tree = 0;
        let s = session_with(FloraConfig::default(), |world, flora, fauna| {
            tree = plant(world, flora, Species::Vaulttree, 6, 4);
            colonist(world, flora, fauna, 4, 3);
            colony::place_store(fauna, STORE_AT, VOXEL_M, room).unwrap();
        });
        assert_eq!(jobs_at(&s, [6, 1, 4]).1, json!(["fell"]), "room {room}: the brush offers fell");
        let painted = edit(&s, json!({"op":"paint","kind":"fell","at":[[6,1,4]],"radius":0.0,"animals":[],"stands":[tree],"instant":true}));
        assert!(painted.ok && painted.count == 1, "room {room}: {painted:?}");
        let id = painted.id.expect("the order's id");
        let took = ticks_until_taken(&s, id, TAKE_BOUND);
        if room > 0.0 {
            assert!(took.is_some(), "room {room}: a free colonist takes the open fell order within {TAKE_BOUND} ticks: {:?}", row(&colony_reply(&s), id));
        } else {
            assert_eq!(took, None, "room {room}: assignment's store gate keeps the order untaken");
            let c = colony_reply(&s);
            let d = row(&c, id).expect("the refused order is still there");
            assert_eq!((d.kind.as_str(), d.status.as_str(), d.by), ("fell", "open", None), "{d:?}");
            assert!(c.colonists.iter().all(|col| col.job != "fell"), "no colonist works a fell job into a full store: {:?}", c.colonists);
        }
        s.close();
    }
}

/// Requirements 1 + 3: **the gate opening lets the order through.** With no colonist, a tree
/// still offers fell and the stroke makes the order; it waits open (nobody to take it). When a
/// colonist arrives (the dev spawn, which brings a store), assignment takes it.
#[test]
fn a_fell_order_painted_before_any_colonist_is_taken_once_one_arrives() {
    let mut tree = 0;
    let s = session_with(FloraConfig::default(), |world, flora, _| {
        tree = plant(world, flora, Species::Vaulttree, 6, 4);
    });
    assert_eq!(jobs_at(&s, [6, 1, 4]), (json!("stand"), json!(["fell"])), "no colonist: the tree still offers fell");
    let painted = edit(&s, json!({"op":"paint","kind":"fell","at":[[6,1,4]],"radius":0.0,"animals":[],"stands":[tree],"instant":true}));
    assert!(painted.ok && painted.count == 1, "{painted:?}");
    let id = painted.id.expect("the order's id");
    assert_eq!(ticks_until_taken(&s, id, 60), None, "nobody exists to take it");
    assert!(row(&colony_reply(&s), id).is_some(), "the order waits, not dropped");

    let spawned = edit(&s, json!({"op":"spawn","at":[1.125, 0.5, 1.125],"n":1}));
    assert!(spawned.ok && spawned.count == 1, "fixture: one colonist arrives: {spawned:?}");
    let c = colony_reply(&s);
    assert_eq!(c.colonists.len(), 1, "fixture: one colonist");
    assert!(c.stores.iter().any(|st| st.capacity > st.held_items), "fixture: the arrival brought a store with room: {:?}", c.stores);
    let took = ticks_until_taken(&s, id, TAKE_BOUND);
    assert!(took.is_some(), "the colonist takes the waiting order within {TAKE_BOUND} ticks: {:?}", row(&colony_reply(&s), id));
    s.close();
}
