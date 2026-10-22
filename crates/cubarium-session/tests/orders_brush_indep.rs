//! ORDERS-BRUSH-TESTS: independent tests for the brush's `paint` edit, `jobs_at` and the
//! colony query's additions, through the public `Session` API on a tiny hand-built world.
//! Expectations come from the frozen interface (brief-orders-ui.md, items 1–4 and 6) and the
//! world's own rules (a store's room, a stand's fruit, a body's pose), not from the
//! implementation's output. Every order knob a test reads is set explicitly here.

use std::time::{Duration, Instant};

use cubarium_observatory::Command;
use cubarium_session::{Prepared, Session, SessionOptions, SimParams};
use cubarium_voxel::{Config, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Founder, Placed, Spot};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, PlantStage, Site, Species};
use cubarium_voxel_sim::colony;
use colony::query::{ColonyEdit, ColonyReply, EditReply, JobsAtReply};
use serde_json::{Value, json};

const W: u32 = 32;
const H: u32 = 16;
const D: u32 = 12;
const VOXEL_M: f64 = 0.25;
/// The order knobs every test runs with (explicit, not the shipped defaults).
const LEVELS: u8 = 4;
const NORMAL: u8 = 2;
const DRONE_MPS: f64 = 0.5;

fn knobs() -> FaunaConfig {
    let mut cfg = FaunaConfig::default();
    cfg.settlement.orders.levels = LEVELS;
    cfg.settlement.orders.normal = NORMAL;
    cfg.settlement.orders.drone_speed_mps = DRONE_MPS;
    cfg
}

/// A soil floor at y = 1 over the whole 32 × 12 plain; nothing else. No night (day mode off),
/// so no body sleeps through a test and the colony reads a fixed noon.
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

/// The world `setup` builds, installed paused; the colony query is the FIFO barrier.
fn session_with(flora_cfg: FloraConfig, setup: impl FnOnce(&mut World, &mut Flora, &mut Fauna)) -> Session {
    let mut world = plain();
    let mut flora = Flora::new(flora_cfg);
    let mut fauna = Fauna::new(knobs());
    colony::install(&mut fauna).unwrap();
    fauna.ecs_mut().insert_resource(colony::Geometry::new(world.config()));
    setup(&mut world, &mut flora, &mut fauna);
    let exec = SimParams { threads: 1, ..Default::default() };
    let session = Session::new(SessionOptions { feed: false, exec: exec.clone(), ..Default::default() });
    session.install(Prepared { world, flora, fauna, label: "orders brush indep".into(), exec });
    session.command(Command::Pause);
    session.query("colony", &Value::Null).unwrap();
    session
}

fn site(x: u32, z: u32) -> Site {
    Site { x, y: 1, z }
}

fn dead_wood(flora: &mut Flora, x: u32, z: u32) {
    let deposit = Deposit { kind: DepositKind::DeadWood, organic: 1.0, mineral: 0.01, energy: 1.0 };
    assert!(flora.deposit_recycled(site(x, z), deposit), "dead wood at ({x}, {z})");
}

fn body(world: &World, flora: &Flora, fauna: &mut Fauna, founder: Founder, x: u32, z: u32) -> (u64, [f64; 3]) {
    let Placed::Body { id, .. } = fauna.place_body(world, flora, founder, Spot::Face(site(x, z)), Default::default()).unwrap() else {
        panic!("a body at ({x}, {z})")
    };
    let a = fauna.view().animals.iter().find(|a| a.id == id).unwrap();
    (id, [a.pose.x, a.pose.y_m, a.pose.z])
}

fn colonist(world: &World, flora: &Flora, fauna: &mut Fauna, x: u32, z: u32) -> u64 {
    let (id, _) = body(world, flora, fauna, Founder::Colonist, x, z);
    colony::make_colonist(fauna, id).unwrap();
    id
}

fn edit(session: &Session, op: Value) -> EditReply {
    let reply = session.edit(&json!({ "colony": op }), Duration::from_secs(5)).unwrap();
    serde_json::from_value(reply).unwrap()
}

fn colony_reply(session: &Session) -> ColonyReply {
    serde_json::from_value(session.query("colony", &Value::Null).unwrap()).unwrap()
}

fn jobs_at(session: &Session, cell: [i64; 3], animal: i64) -> JobsAtReply {
    serde_json::from_value(session.query("jobs_at", &json!({ "cell": cell, "animal": animal })).unwrap()).unwrap()
}

fn jobs(r: &JobsAtReply) -> Value {
    serde_json::to_value(&r.jobs).unwrap()
}

fn close(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(p, q)| (p - q).abs() < 1e-9)
}

/// Step `n` ticks, then wait (bounded, on the status) until the tick is reached.
fn step(session: &Session, n: u32) -> u64 {
    let target = session.status().tick + u64::from(n);
    session.command(Command::Step(n));
    let deadline = Instant::now() + Duration::from_secs(30);
    while session.status().tick < target {
        assert!(Instant::now() < deadline, "stepping {n} ticks never reached tick {target}");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(session.status().tick, target, "a paused step stops on its tick");
    target
}

/// Requirement 1 + 2 (gather) + 5: the footprint is a Euclidean disc of `radius` cells round
/// each sample, wrapped at x = 0, resolved to the column's top whatever the sample's y; gather
/// keeps only sites holding something now; one order for the stroke, one id.
#[test]
fn paint_footprint_is_a_wrapped_euclidean_disc_and_gather_keeps_only_stocked_sites() {
    // Sample at (0, 5), radius 2.5 cells. Offsets (dx, dz) and why:
    //   (-2, +1) → (30, 6): √5 ≈ 2.24 in; across the seam; Manhattan 3 would leave it out.
    //   (+2,  0) → ( 2, 5): in.   (-1, 0) → (31, 5): in, across the seam.
    //   (-2, +2) → (30, 7): √8 ≈ 2.83 out, though Chebyshev 2 would take it.
    //   (+3,  0) → ( 3, 5) and (-3, 0) → (29, 5): out.
    let inside = [(30, 6), (2, 5), (31, 5)];
    let outside = [(30, 7), (3, 5), (29, 5)];
    let session = session_with(FloraConfig::default(), |_, flora, _| {
        for &(x, z) in inside.iter().chain(&outside) {
            dead_wood(flora, x, z);
        }
    });
    // The sample is in the air above the column (y = 9): its column's top is what counts.
    let reply = edit(&session, json!({"op":"paint","kind":"gather","at":[[0,9,5]],"radius":2.5,"animals":[],"instant":true}));
    assert!(reply.ok, "{reply:?}");
    assert_eq!(reply.count, inside.len() as u32, "exactly the stocked sites inside the wrapped disc");
    assert_eq!(reply.ids.len(), 1, "one gather order for the stroke");
    assert_eq!(reply.id, Some(reply.ids[0]));
    let c = colony_reply(&session);
    assert_eq!(c.designations.len(), 1);
    assert_eq!(c.designations[0].id, reply.ids[0]);
    assert_eq!(c.designations[0].kind, "gather");
    assert_eq!(c.designations[0].cells, inside.len() as u32);
}

/// Requirement 2 (fell) + 5 + 6: fell takes a stand only when the fell job's own gate accepts
/// it now (a store with room for its wood); `jobs_at` offers fell exactly when painting would
/// make the order, fell before gather; `ids` names each order made.
#[test]
fn fell_follows_the_jobs_store_room_gate_and_jobs_at_agrees_with_paint() {
    for room in [100.0, 0.0] {
        let session = session_with(FloraConfig::default(), |world, flora, fauna| {
            for x in [5, 9] {
                flora.place_plant(world, Species::Vaulttree, site(x, 4), PlantStage::Mature).unwrap();
                assert_eq!(flora.view().stand_at(site(x, 4)).unwrap().fruit, 0.0, "no fruit: gather has nothing here");
            }
            colonist(world, flora, fauna, 7, 6);
            colony::place_store(fauna, [1.625, 0.5, 1.625], VOXEL_M, room).unwrap();
        });
        let offered = jobs_at(&session, [5, 1, 4], -1);
        assert_eq!(serde_json::to_value(offered.target).unwrap(), "stand");
        let painted = edit(&session, json!({"op":"paint","kind":"fell","at":[[5,1,4],[9,1,4],[5,1,4]],"radius":0.0,"animals":[]}));
        if room > 0.0 {
            assert_eq!(jobs(&offered), json!(["fell"]), "a stand without fruit offers fell only");
            assert!(painted.ok, "{painted:?}");
            assert_eq!(painted.count, 2, "one order per stand, the repeated sample once");
            assert_eq!(painted.ids.len(), 2);
            assert_ne!(painted.ids[0], painted.ids[1]);
            assert_eq!(painted.id, Some(painted.ids[0]));
            let c = colony_reply(&session);
            let mut made: Vec<u64> = c.designations.iter().map(|d| d.id).collect();
            made.sort_unstable();
            let mut ids = painted.ids.clone();
            ids.sort_unstable();
            assert_eq!(made, ids, "ids are exactly the designations the edit made");
            assert!(c.designations.iter().all(|d| d.kind == "fell"));
        } else {
            assert_eq!(jobs(&offered), json!([]), "a store with no room: the fell gate refuses");
            assert!(!painted.ok, "fell over gated stands resolves nothing: {painted:?}");
            assert!(colony_reply(&session).designations.is_empty());
        }
    }
}

/// Requirement 2 (hunt) + 7 (`at`): hunt takes non-colonist animals standing in the painted
/// columns plus the clicked ids, never a colonist; each row's `at` is its animal's pose in
/// metres, and follows the animal when it moves (not frozen where it stood at creation).
#[test]
fn hunt_takes_column_animals_and_clicked_ids_never_colonists_and_at_follows_the_animal() {
    let mut a = (0, [0.0; 3]);
    let mut b = (0, [0.0; 3]);
    let mut c_id = 0;
    let session = session_with(FloraConfig::default(), |world, flora, fauna| {
        a = body(world, flora, fauna, Founder::Browser, 18, 6);
        b = body(world, flora, fauna, Founder::Browser, 26, 6);
        let (id, _) = body(world, flora, fauna, Founder::Colonist, 10, 6);
        c_id = id;
    });
    // Our oracle's units: the pose a body is placed with is metres (the cell's centre).
    assert!((a.1[0] - 18.5 * VOXEL_M).abs() <= VOXEL_M && (a.1[2] - 6.5 * VOXEL_M).abs() <= VOXEL_M, "{:?}", a.1);
    // The colonist's column and browser a's column are painted; browser b and the colonist
    // (again) come in as clicked ids, with an id no animal has.
    let reply = edit(
        &session,
        json!({"op":"paint","kind":"hunt","at":[[18,1,6],[10,1,6]],"radius":0.0,"animals":[b.0, c_id, 999_999],"instant":true}),
    );
    assert!(reply.ok, "{reply:?}");
    assert_eq!((reply.count, reply.ids.len()), (2, 2), "a and b, never the colonist: {reply:?}");
    assert!(jobs(&jobs_at(&session, [-1, -1, -1], c_id as i64)).as_array().unwrap().is_empty());
    let rows = colony_reply(&session).designations;
    let at_of = |pose: [f64; 3]| rows.iter().find(|d| d.kind == "hunt" && d.at.is_some_and(|p| close(p, pose))).map(|d| d.id);
    let row_a = at_of(a.1).expect("a hunt row at browser a's pose, in metres");
    assert!(at_of(b.1).is_some(), "a hunt row at browser b's pose, in metres");
    // Move browser a (the world edit `move_animal`, applied at once while paused): the row must
    // report where it is now, displaced by exactly the cells it was moved, in metres.
    let to = (22u32, 9u32);
    let moved = session.edit(&json!({"op":"move_animal","id":a.0,"at":{"x":to.0,"z":to.1}}), Duration::from_secs(5)).unwrap();
    assert_eq!(moved["ok"], true, "{moved}");
    let s = &moved["site"];
    let d = |k: &str, from: u32| (s[k].as_f64().unwrap() - f64::from(from)) * VOXEL_M;
    let now = [a.1[0] + d("x", 18), a.1[1] + d("y", 1), a.1[2] + d("z", 6)];
    assert_eq!((s["x"].as_u64(), s["z"].as_u64()), (Some(u64::from(to.0)), Some(u64::from(to.1))), "{moved}");
    assert!(!close(now, a.1));
    let row = colony_reply(&session).designations.into_iter().find(|d| d.id == row_a).unwrap();
    assert!(row.at.is_some_and(|p| close(p, now)), "the hunt's at {:?} follows its animal to {now:?}", row.at);
}

/// Requirement 3: a refused stroke applies nothing and consumes no id that a later order
/// would show: the next good order gets the id it gets in a world that saw no refusal.
#[test]
fn refused_strokes_apply_nothing_and_consume_no_ids() {
    let setup = |world: &mut World, flora: &mut Flora, fauna: &mut Fauna| {
        dead_wood(flora, 4, 4);
        body(world, flora, fauna, Founder::Colonist, 10, 6);
    };
    let good = json!({"op":"paint","kind":"gather","at":[[4,1,4]],"radius":0.0,"animals":[],"instant":true});
    let fresh = session_with(FloraConfig::default(), setup);
    let expected = edit(&fresh, good.clone()).ids;

    let session = session_with(FloraConfig::default(), setup);
    let before = session.query("colony", &Value::Null).unwrap();
    for (why, op) in [
        ("nothing picked", json!({"op":"paint","kind":"gather","at":[],"radius":3.0,"animals":[]})),
        // Each out-of-bounds stroke also holds a good sample: nothing of it may apply.
        ("x past the ring's cells", json!({"op":"paint","kind":"gather","at":[[4,1,4],[W,1,4]],"radius":0.0,"animals":[]})),
        ("y above the world", json!({"op":"paint","kind":"gather","at":[[4,1,4],[4,H,4]],"radius":0.0,"animals":[]})),
        ("z past the depth", json!({"op":"paint","kind":"gather","at":[[4,1,4],[4,1,D]],"radius":0.0,"animals":[]})),
        ("negative x", json!({"op":"paint","kind":"gather","at":[[4,1,4],[-1,1,4]],"radius":0.0,"animals":[]})),
        ("no stocked site", json!({"op":"paint","kind":"gather","at":[[20,1,8]],"radius":1.5,"animals":[]})),
        ("no stand", json!({"op":"paint","kind":"fell","at":[[4,1,4]],"radius":2.0,"animals":[]})),
        // The painted column holds only a colonist's body; the clicked id is no animal.
        ("only a colonist and a missing id", json!({"op":"paint","kind":"hunt","at":[[10,1,6]],"radius":0.0,"animals":[999_999]})),
    ] {
        let r = edit(&session, op);
        assert!(!r.ok, "{why}: {r:?}");
        assert_eq!((r.id, r.count, r.ids.len()), (None, 0, 0), "{why}");
        assert_eq!(session.query("colony", &Value::Null).unwrap(), before, "{why}: nothing applied");
    }
    assert_eq!(edit(&session, good).ids, expected, "refusals consumed no id");
}

/// Requirement 4 + 7 (`orders`): priority absent → normal dots, given → that many, clamped
/// to 1..=levels; the colony reply carries the dot knobs.
#[test]
fn paint_priority_sets_dots_clamped_and_the_reply_carries_the_knobs() {
    let session = session_with(FloraConfig::default(), |_, flora, _| {
        for x in [3, 6, 9, 12] {
            dead_wood(flora, x, 4);
        }
    });
    let mut want = Vec::new();
    for (x, priority, dots) in [(3, None, NORMAL), (6, Some(1), 1), (9, Some(LEVELS + 5), LEVELS), (12, Some(0), 1)] {
        let mut op = json!({"op":"paint","kind":"gather","at":[[x,1,4]],"radius":0.0,"animals":[],"instant":true});
        if let Some(p) = priority {
            op["priority"] = json!(p);
        }
        let r = edit(&session, op);
        assert!(r.ok, "{r:?}");
        want.push((r.ids[0], dots));
    }
    let c = colony_reply(&session);
    for (id, dots) in want {
        assert_eq!(c.designations.iter().find(|d| d.id == id).unwrap().priority, dots, "order {id}");
    }
    assert_eq!((c.orders.levels, c.orders.normal), (LEVELS, NORMAL));
}

/// Requirement 4 + 7 (drone): without `instant` a painted order waits for its drone; the row
/// gives the store it flew from and its launch tick, and `eta − launched` is the straight
/// flight (x wrapped) at the drone speed; it is delivered at the ETA and not one tick before.
#[test]
fn painted_order_flies_from_the_store_and_arrives_at_its_eta() {
    let store = [0.375, 0.5, 0.375];
    let session = session_with(FloraConfig::default(), |_, flora, fauna| {
        dead_wood(flora, 31, 4);
        colony::place_store(fauna, store, VOXEL_M, 100.0).unwrap();
    });
    let launched = session.status().tick;
    let r = edit(&session, json!({"op":"paint","kind":"gather","at":[[31,1,4]],"radius":0.0,"animals":[]}));
    assert!(r.ok, "{r:?}");
    let row = colony_reply(&session).designations.into_iter().find(|d| d.id == r.ids[0]).unwrap();
    let at = row.at.expect("a gather has a place");
    // Metres: the site's cell centre, not voxel indices.
    assert!(close(at, [31.5 * VOXEL_M, 1.5 * VOXEL_M, 4.5 * VOXEL_M]), "{at:?}");
    let nd = row.not_delivered.expect("en route until its drone lands");
    assert_eq!(nd.reason, "en_route");
    assert_eq!(nd.from, Some(store), "flown from the colony's store");
    assert_eq!(nd.launched_tick, launched);
    let ring = f64::from(W) * VOXEL_M;
    let dx = (at[0] - store[0]).abs();
    let dx = dx.min(ring - dx);
    let dist = (dx * dx + (at[1] - store[1]).powi(2) + (at[2] - store[2]).powi(2)).sqrt();
    let flight = dist / DRONE_MPS * f64::from(cubarium_voxel_fauna::TICK_HZ);
    let eta = nd.eta_tick.unwrap();
    // The ETA is a whole tick: the flight rounded up (never early), within one tick.
    assert!(((eta - launched) as f64) >= flight - 1e-9 && ((eta - launched) as f64) < flight + 1.0, "eta {eta}, launched {launched}, flight {flight} ticks");
    step(&session, (eta - launched - 1) as u32);
    let row = colony_reply(&session).designations.into_iter().find(|d| d.id == r.ids[0]).unwrap();
    let nd_late = row.not_delivered.expect("one tick before the ETA it is still in flight");
    assert_eq!((nd_late.from, nd_late.launched_tick, nd_late.eta_tick), (Some(store), launched, Some(eta)), "the flight's record holds as time passes");
    step(&session, 1);
    let row = colony_reply(&session).designations.into_iter().find(|d| d.id == r.ids[0]).unwrap();
    assert!(row.not_delivered.is_none(), "delivered at its ETA: {:?}", row.not_delivered);
}

/// Requirement 6: jobs in the fixed order fell, gather, hunt (a fruiting stand offers both,
/// fell first); bare ground and empty air offer nothing.
#[test]
fn jobs_at_lists_fell_before_gather_on_a_fruiting_stand_and_nothing_on_ground_or_air() {
    let mut cfg = FloraConfig::default();
    cfg.vaulttree.flower_s = 0.0;
    cfg.vaulttree.fruit_rest_s = 0.0;
    cfg.vaulttree.fruit_drop_s = 1000.0;
    cfg.vaulttree.fruit_per_s = 1.0;
    cfg.vaulttree.fruit_cap = 0.01;
    cfg.vaulttree.pollination_floor = 1.0;
    let session = session_with(cfg, |world, flora, fauna| {
        flora.place_plant(world, Species::Vaulttree, site(4, 4), PlantStage::Mature).unwrap();
        flora.stagger_founder_crops(world);
        assert!(flora.view().stand_at(site(4, 4)).unwrap().fruit > 0.0, "fixture: the stand fruits");
        colonist(world, flora, fauna, 7, 6);
        colony::place_store(fauna, [1.625, 0.5, 1.625], VOXEL_M, 100.0).unwrap();
    });
    let tree = jobs_at(&session, [4, 1, 4], -1);
    assert_eq!(jobs(&tree), json!(["fell", "gather"]));
    let ground = jobs_at(&session, [20, 1, 8], -1);
    assert_eq!((jobs(&ground), serde_json::to_value(ground.target).unwrap()), (json!([]), json!("ground")));
    let air = jobs_at(&session, [20, 9, 8], -1);
    assert_eq!((jobs(&air), serde_json::to_value(air.target).unwrap()), (json!([]), json!("none")));
}

/// The field guide's display name for a sim id: game/data/field_guide.md's `## Name` heading
/// over its `id:` line (the file the Godot guide shows titles from).
fn guide_name(id: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../game/data/field_guide.md");
    let text = std::fs::read_to_string(path).unwrap();
    let mut heading = None;
    for line in text.lines() {
        if let Some(h) = line.strip_prefix("## ") {
            heading = Some(h.trim().to_string());
        } else if line.trim() == format!("id: {id}") {
            return heading.expect("an id under a heading");
        }
    }
    panic!("no field guide entry for {id}")
}

/// Requirement 6 (`species`): the display name the field guide uses. Read strictly, that is
/// the guide's title (e.g. "Veilhound"), not the sim's code id, which for the pack predator is
/// a retired name that must never reach the screen.
#[test]
#[ignore = "ORDERS-BRUSH-TESTS: fails today, jobs_at species returns the sim code id; see the report"]
fn jobs_at_species_is_the_field_guides_display_name() {
    let mut hound = 0;
    let session = session_with(FloraConfig::default(), |world, flora, fauna| {
        flora.place_plant(world, Species::Vaulttree, site(4, 4), PlantStage::Mature).unwrap();
        hound = body(world, flora, fauna, Founder::Chorister, 18, 6).0;
    });
    let animal = jobs_at(&session, [-1, -1, -1], hound as i64);
    assert_eq!(animal.species.as_deref(), Some(guide_name(Founder::Chorister.name()).as_str()));
    let stand = jobs_at(&session, [4, 1, 4], -1);
    assert_eq!(stand.species.as_deref(), Some(guide_name(Species::Vaulttree.name()).as_str()));
}

/// Requirement 8 (the new fixtures): each parses into the real type and round-trips; the
/// seam fixture's stroke crosses x = 0; the tree fixture lists fell before gather; the colony
/// fixture keeps one order in each of the four states and its drone row is self-consistent.
#[test]
fn new_fixtures_parse_round_trip_and_say_what_they_claim() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../game/tests/colony_fixtures");
    let read = |name: &str| -> Value { serde_json::from_slice(&std::fs::read(dir.join(name)).unwrap()).unwrap() };
    fn trip<T: serde::de::DeserializeOwned + serde::Serialize>(v: &Value) -> T {
        let t: T = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(&serde_json::to_value(&t).unwrap(), v, "round trip");
        t
    }
    for name in ["edit_paint.json", "edit_paint_seam.json", "edit_paint_hunt_click.json"] {
        let v = read(name);
        let ColonyEdit::Paint { at, radius, animals, .. } = trip::<ColonyEdit>(&v["colony"]) else { panic!("{name} is a paint") };
        assert!(radius >= 0.0 && (!at.is_empty() || !animals.is_empty()), "{name}");
        if name == "edit_paint_seam.json" {
            assert!(at.iter().any(|p| p[0] == 0) && at.iter().any(|p| p[0] > 1), "{name} crosses x = 0: {at:?}");
        }
    }
    let r = trip::<EditReply>(&read("reply_edit_paint.json"));
    assert!(r.ok && r.id == r.ids.first().copied());
    let tree = trip::<JobsAtReply>(&read("reply_jobs_at_tree.json"));
    assert_eq!(jobs(&tree), json!(["fell", "gather"]));
    let ground = trip::<JobsAtReply>(&read("reply_jobs_at_ground.json"));
    assert!(ground.jobs.is_empty());
    trip::<JobsAtReply>(&read("reply_jobs_at_animal.json"));
    let colony = trip::<ColonyReply>(&read("reply_colony.json"));
    let row = |id: u64| colony.designations.iter().find(|d| d.id == id).unwrap_or_else(|| panic!("order {id}"));
    assert!(row(57).interrupted.is_some(), "57 interrupted");
    assert!(row(58).blocked.is_some(), "58 impossible");
    assert!(!row(59).refused.is_empty(), "59 refused");
    let nd = row(60).not_delivered.as_ref().expect("60 not delivered");
    assert!(nd.from.is_some() && nd.eta_tick.is_some_and(|e| e >= nd.launched_tick), "{nd:?}");
}
