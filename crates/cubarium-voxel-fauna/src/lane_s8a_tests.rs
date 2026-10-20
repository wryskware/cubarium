//! ECS-C-TESTS-3: independent tests for ECS-S8a COMPONENT-APPLIES (aa01e654, 4bad0dfe: the
//! serial applies write the bodies through a lane, `crate::live::Cx`), and ASTRA-FIX-1 R1.
//!
//! Oracles are the rules in those messages, the plan's §1/§2 and Astra's ECS review (Phase C
//! §3), and hand-worked cases; never the current output:
//! - a lane's bodies are the listed bodies **in id order** (whatever order the ECS query
//!   iterates), then the pending spawns at the tail; a body a lane removes is unlisted for
//!   every later lane of the tick and keeps its entity until the barrier; a spawn gets its
//!   entity only at the barrier; the frozen roster changes only at a frozen point;
//! - the frozen roster read through the core inside a lane is a stale read: a debug build
//!   panics on it (ECS-S8b: the roster left the core, so the read no longer compiles; the two
//!   runtime tests of it are retired, see below);
//! - eaters on one stock bite in id order, each what the lower ids left;
//! - two groomers on one rider: the lower id takes it, once; a rider killed earlier in the
//!   same lane (the hits) is not groomed, dies once, and despawns at the barrier;
//! - a newborn is a pending spawn on its birth tick: the deaths' pass and the burrs pass it
//!   by; from the next tick it is a body like any other;
//! - several bodies dying on one face in one tick (one gestating, one carrying a rider):
//!   each departs once, the gestation fails once, the rider is freed alive, the books close;
//! - an anchored colony is out of the bodies between the split tick's parts and back after
//!   it, aged exactly one tick a tick (births on and off);
//! - between the split tick's parts the roster is readable and equals the components, and
//!   the split tick saves what a whole step saves;
//! - with `profile`, a tick scatters the roster into the components only after a
//!   between-ticks write, and then once (ECS-S8b: roster mode is gone, so never: a
//!   between-ticks write goes to the components in its own lane);
//! - (ASTRA-FIX-1 R1) the owner's snapshot encoder writes the save extensions.
//!
//! Cases that need the in-tick lane itself go through `Fauna::with_bodies` and
//! `Bodies::lane` (the seam a stage runs on); the rest through the public step, the
//! split-tick API and `Fauna::lane`.

#[path = "predation_fixture.rs"]
#[allow(dead_code)]
mod fixture;

use crate::ecs::{AnimalId, IdIndex};
use crate::{Actions, Activity, Animal, Attachment, Command, Departure, Fauna, FaunaConfig, Founder, Grooming, Scripted, StartingStores};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Site, Species as Plant};
use fixture::*;

/// A marker that moves a body's entity to an archetype of its own, so the body query no
/// longer iterates the bodies in id order (checked where it is used).
#[derive(bevy_ecs::component::Component)]
struct Shuffled;

fn shuffle(f: &mut Fauna, id: u64) {
    let e = f.ecs().resource::<IdIndex>().get(id).expect("the body has an entity");
    f.ecs_mut().entity_mut(e).insert(Shuffled);
}

/// The ids in the order the body query iterates them.
fn query_order(f: &mut Fauna) -> Vec<u64> {
    let w = f.ecs_mut();
    let mut q = w.query::<&AnimalId>();
    q.iter(w).map(|a| a.0).collect()
}

fn lane_ids(cx: &crate::live::Cx<'_>) -> Vec<u64> {
    cx.animals.iter().map(|a| a.id).collect()
}

/// The frozen roster's ids (ECS-S8b: the roster is the bodies' own resource, read through
/// the stage's bodies).
fn roster_ids(rows: &[Animal]) -> Vec<u64> {
    rows.iter().map(|a| a.id).collect()
}

fn has_entity(f: &Fauna, id: u64) -> bool {
    f.ecs().resource::<IdIndex>().get(id).is_some()
}

/// Everything a body holds, organic (its tissue and reserve, gut, gut seeds, stomach).
fn whole(a: &Animal) -> f64 {
    a.organic() + a.gut.organic + a.gut_seeds.total().organic + a.stomach.total().organic
}

fn still(f: &mut Fauna, id: u64, feed: f64) {
    assert!(f.set_controller(id, Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed }]))));
}

/// Three resting bodies on the plain (ids rising), their entities made.
fn three_bodies() -> (World, Fauna, Vec<u64>) {
    let w = clock_off(3);
    let mut f = Fauna::new(FaunaConfig::default());
    let mut ids = Vec::new();
    for (k, founder) in [Founder::Browser, Founder::Loftstrider, Founder::Browser].into_iter().enumerate() {
        let id = introduce(&mut f, &w, founder, StartingStores::FULL);
        place(&mut f, id, 2.0 + 4.0 * k as f64, LANE_Z, EAST);
        ids.push(id);
    }
    f.settle();
    (w, f, ids)
}

// ------------------------------------------------------------------ the lane's bodies

/// **A lane's bodies are the listed bodies in id order, then its spawns; a removal is
/// unlisted until the barrier** (S8a's `Cx` over the components). The lowest id's entity is
/// moved to an archetype of its own, so the query no longer iterates in id order. In one tick (no barrier
/// between): a first lane removes the middle body and spawns a new one; a second lane sees
/// the survivors in id order with the spawn at the tail and no removed body; the frozen
/// roster still holds what the tick began with until a frozen point gathers. The removed
/// body keeps its entity and the spawn has none until the barrier; after it the entity set
/// is the roster's and every body agrees.
#[test]
fn a_lane_lists_bodies_in_id_order_with_spawns_at_the_tail_and_removals_gone_until_the_barrier() {
    let (_w, mut f, ids) = three_bodies();
    shuffle(&mut f, ids[0]);
    assert_ne!(query_order(&mut f), ids, "fixture: the query does not iterate in id order");
    let born = f.with_bodies(|core, bodies| {
        let born = bodies.lane(core, |cx| {
            assert_eq!(lane_ids(cx), ids, "a lane's bodies in id order, whatever the query's order");
            let k = cx.animals.index_of(ids[1]).expect("the middle body");
            let mut n = cx.animals.remove(k);
            n.id = cx.ledger.births;
            cx.ledger_mut().births += 1;
            cx.insert(n);
            assert_eq!(lane_ids(cx), vec![ids[0], ids[2], n.id], "the spawn at the tail at once");
            n.id
        });
        bodies.lane(core, |cx| {
            assert_eq!(lane_ids(cx), vec![ids[0], ids[2], born], "a later lane: the removal unlisted, the spawn at the tail");
            assert!(cx.animal_by_id(ids[1]).is_none(), "the removed body is not found by id");
            assert_eq!(cx.animal_by_id(born).map(|a| a.id), Some(born), "the spawn is found by id");
        });
        assert_eq!(roster_ids(bodies.roster()), ids, "the frozen roster changes only at a frozen point");
        bodies.to_frozen(core);
        assert_eq!(roster_ids(bodies.roster()), vec![ids[0], ids[2], born], "a frozen point gathers the lane's bodies in id order");
        born
    });
    assert!(has_entity(&f, ids[1]), "a removed body keeps its entity until the barrier");
    assert!(!has_entity(&f, born), "a spawn has no entity before the barrier");
    f.settle();
    assert!(!has_entity(&f, ids[1]), "the barrier despawns the removed body");
    assert!(has_entity(&f, born), "the barrier spawns the new one");
    assert!(f.bodies_agree(), "after the barrier the components are the roster");
}

// ECS-S8b: the two tests that a debug build panics on the frozen roster read through the
// core inside a lane (in-tick through `Bodies::lane`, out-of-tick through `Fauna::lane`) are
// retired, not weakened: the roster moved out of `FaunaCore` into its own resource, so the
// read they made (`let core: &FaunaCore = cx; core.animals`) no longer compiles, and inside a
// lane neither the stage's bodies nor the owner (each mutably borrowed by the lane) can reach
// the roster at all. The stale read is now a compile error rather than a debug panic.

// ------------------------------------------------------------------ eaters on one stock

const FACE: Site = Site { x: 8, y: SURFACE_Y, z: 6 };

/// A browser on [`FACE`], still, feeding every tick (no spill: what it bites is what it
/// swallows).
fn eater(f: &mut Fauna, w: &World) -> u64 {
    assert!(f.apply(
        w,
        Command::IntroduceFounder { x: i64::from(FACE.x), z: FACE.z, founder: Founder::Browser, stores: StartingStores { body: 0.8, reserve: 0.5 }, heading_rad: 0.0 }
    ));
    let id = f.animals().last().unwrap().id;
    still(f, id, 1.0);
    id
}

/// `n` identical browsers feeding on one full-grown bloomcrown, the first one's entity in an
/// archetype of its own when `shuffled` (with three, the query then no longer iterates them
/// in id order).
fn eaters(n: usize, shuffled: bool) -> (World, Flora, Fauna, Vec<u64>) {
    let w = clock_off(5);
    let mut flora = Flora::new(FloraConfig::default());
    let wood = flora.config().species(Plant::Bloomcrown).wood_max;
    assert!(flora.apply(&w, FloraCommand::SeedOnFace { site: FACE, species: Plant::Bloomcrown, wood }));
    let mut c = FaunaConfig::default();
    c.founders[Founder::Browser.index()].bite_spill_fraction = 0.0;
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    let ids: Vec<u64> = (0..n).map(|_| eater(&mut f, &w)).collect();
    f.settle();
    if shuffled {
        shuffle(&mut f, ids[0]);
        assert_ne!(query_order(&mut f), ids, "fixture: the query does not iterate in id order");
    }
    (w, flora, f, ids)
}

/// **Eaters on one stock bite in id order, each what the lower ids left** (the act's serial
/// pass, a lane in id order). Three identical browsers on one bloomcrown, the query's order
/// not the id order; beside them a lone twin of the same browser on its own stand, stepped
/// in lockstep. On the first tick anyone bites, all three bite; the lowest id is exactly the
/// lone twin (it bit the untouched stock), the second holds less than the lone twin and the
/// third less than the second (a browser's bite comes off what the stand holds, and the
/// stand holds less after each bite). Reversed order makes the lowest id the shortest; an
/// eater reading the stock as the tick began bites as much as the lone twin; a lane that
/// lost the id order loses bodies to its id lookups. At 1 and 4 threads.
#[test]
fn eaters_on_one_stock_bite_in_id_order_each_what_the_lower_ids_left() {
    for threads in [1, 4] {
        let (w, mut flora, mut f, ids) = eaters(3, true);
        let (_, mut flora1, mut lone, one) = eaters(1, false);
        let mut bit = false;
        for _ in 0..40 {
            f.step_with(&w, &mut flora, threads);
            lone.step_with(&w, &mut flora1, threads);
            if f.ledger.bites > 0 || lone.ledger.bites > 0 {
                bit = true;
                break;
            }
        }
        assert!(bit, "fixture: a bite within 40 ticks");
        assert_eq!(lone.ledger.bites, 1, "fixture: the lone twin bit on that tick");
        assert_eq!(f.ledger.bites, 3, "every eater bit on that tick ({threads} threads)");
        let held: Vec<f64> = ids.iter().map(|&id| whole(&animal(&f, id))).collect();
        let alone = whole(&animal(&lone, one[0]));
        assert_eq!(held[0], alone, "the lowest id bit the untouched stock ({threads} threads)");
        assert!(held[1] < alone && held[2] < held[1], "each later id bit what the lower left: {held:?} against {alone} ({threads} threads)");
    }
}

// ------------------------------------------------------------------ grooming

const SP: Founder = Founder::Seedporter;
const LJ: Founder = Founder::Lanternjaw;

/// Seedporter groomers at `groomer_x` (ids rising in that order), a seedporter host at 2.2 m
/// and a lanternjaw rider on it (the last two ids), all still and not feeding; grooming
/// within 0.4 m after 0.25 s of contact (groom_tests' scene, with more groomers).
fn groom_scene(groomer_x: &[f64]) -> (World, Flora, Fauna, Vec<u64>, u64, u64) {
    let world = clock_off(903);
    let flora = Flora::new(FloraConfig::default());
    let mut c = FaunaConfig::default();
    for p in &mut c.founders {
        p.active = Activity::Always;
        p.catch_bellwings = false;
        p.herding = crate::Herding::default();
    }
    c.perception.remote_hz = f64::from(crate::TICK_HZ);
    let p = &mut c.founders[SP.index()];
    p.grooming = Grooming { groom_radius_m: 0.4, groom_s: 0.25, groom_seek_m: 3.0 };
    p.gut.stomach_k = 10.0;
    p.gut.s0 = 0.0;
    p.vigilance = crate::Vigilance::default();
    p.bite_spill_fraction = 0.0;
    p.senses.sight_still_fraction = 1.0;
    p.senses.sight_half_angle_deg = 180.0;
    let mut fauna = Fauna::new(c);
    fauna.set_births_enabled(false);
    let mut groomers = Vec::new();
    for &x in groomer_x {
        let g = introduce(&mut fauna, &world, SP, StartingStores::FULL);
        groomers.push((g, x));
    }
    let h = introduce(&mut fauna, &world, SP, StartingStores::FULL);
    let r = introduce(&mut fauna, &world, LJ, StartingStores { body: 0.08, reserve: 0.3 });
    for &(id, x) in groomers.iter().chain(&[(h, 2.2), (r, 2.2)]) {
        place(&mut fauna, id, x, LANE_Z, EAST);
        animal_mut(&mut fauna, id).pose.y_m = SURFACE_M;
        drive(&mut fauna, id, 0.0, false);
    }
    animal_mut(&mut fauna, r).attached = Some(Attachment { host: h });
    fauna.settle();
    (world, flora, fauna, groomers.into_iter().map(|g| g.0).collect(), h, r)
}

fn grooming_ticks(f: &Fauna) -> u64 {
    (f.config.founder(SP).grooming.groom_s / crate::DT).ceil() as u64
}

/// **Two groomers on one rider: the lower id takes it, once** (grooming in the hits' lane,
/// in groomer id order, each reading the lane's bodies). Two seedporters 0.2 m either side
/// of the host, both in contact from the first tick, so both reach the grooming time on the
/// same tick. Real ticks, 1 and 4 threads. The rider departs once, groomed; the lower id
/// gains more than half the rider's organic matter, the higher id gains nothing (it only
/// respires); the books close.
#[test]
fn two_groomers_on_one_rider_the_lower_id_takes_it_once() {
    for threads in [1, 4] {
        let (world, mut flora, mut fauna, g, _h, r) = groom_scene(&[2.0, 2.4]);
        let prey = whole(&animal(&fauna, r));
        let before = [whole(&animal(&fauna, g[0])), whole(&animal(&fauna, g[1]))];
        for _ in 0..grooming_ticks(&fauna) + 2 {
            fauna.step_with(&world, &mut flora, threads);
        }
        assert!(fauna.view().animal(r).is_none(), "the rider was groomed off ({threads} threads)");
        assert_eq!(fauna.ledger.departed_founder(LJ, Departure::Groomed), 1, "one grooming death");
        assert_eq!(fauna.ledger.groomed_by_groomer[SP.index()], 1, "booked once");
        assert_eq!(fauna.ledger.deaths, 1, "one death in all");
        let gain = [whole(&animal(&fauna, g[0])) - before[0], whole(&animal(&fauna, g[1])) - before[1]];
        assert!(gain[0] > 0.5 * prey, "the lower id ate the rider: gained {} of {prey}", gain[0]);
        assert!(gain[1] < 0.0, "the higher id ate nothing: {}", gain[1]);
        assert_closes(&fauna, "two groomers");
        let fv = flora.view();
        assert!((fv.organic() - fv.ledger.expected_organic()).abs() <= 1e-11 * fv.organic().abs().max(1.0), "the plant layer's books close");
    }
}

/// **A rider killed by a hit is not groomed in the same lane, and despawns at the
/// barrier.** One groomer one tick short of its grooming time; then, in one in-tick lane,
/// the stage's order: a lethal hit on the rider, then grooming. The rider dies once, killed
/// (not groomed); the groomer ate nothing of it; it keeps its entity until the barrier and
/// loses it there; the books close. A grooming that read the bodies as the tick began would
/// find the rider still riding and kill it a second time.
#[test]
fn a_rider_killed_by_a_hit_is_not_groomed_in_that_lane_and_despawns_at_the_barrier() {
    let (world, mut flora, mut fauna, g, _h, r) = groom_scene(&[2.0]);
    let n = grooming_ticks(&fauna);
    for _ in 0..n - 1 {
        fauna.step_with(&world, &mut flora, 1);
    }
    assert!(fauna.view().animal(r).is_some(), "fixture: not yet groomed");
    let before = animal(&fauna, g[0]).stomach.total().organic;
    let view = world.view();
    fauna.with_bodies(|core, bodies| {
        core.tick += 1;
        bodies.lane(core, |cx| {
            crate::step::apply_hit(cx, &mut flora, r, 1.0, Founder::Chorister, Some(&view));
            assert!(cx.animal_by_id(r).is_none(), "the hit killed the rider");
            crate::groom::step(cx, &view, &mut flora);
        });
    });
    assert!(has_entity(&fauna, r), "the dead rider keeps its entity until the barrier");
    fauna.settle();
    assert!(!has_entity(&fauna, r), "the barrier despawns it");
    assert_eq!(fauna.ledger.departed_founder(LJ, Departure::Killed { by: Founder::Chorister }), 1, "killed once");
    assert_eq!(fauna.ledger.departed_founder(LJ, Departure::Groomed), 0, "not groomed");
    assert_eq!(fauna.ledger.deaths, 1, "one death");
    assert_eq!(animal(&fauna, g[0]).stomach.total().organic, before, "the groomer ate nothing of it");
    assert_closes(&fauna, "hit then groom");
}

// ------------------------------------------------------------------ a newborn's first tick

const MOTHER_AT: Site = Site { x: 5, y: SURFACE_Y, z: 6 };

/// A browser mother that conceives at once and carries for `gestation_ticks` (test values),
/// still, on [`MOTHER_AT`], its lineage's coat 1, drowning only after 1000 s.
fn mother_scene(gestation_ticks: f64, flora: FloraConfig) -> (World, Flora, Fauna, u64) {
    let w = clock_off(7);
    let flora = Flora::new(flora);
    let mut c = FaunaConfig::default();
    let p = &mut c.founders[Founder::Browser.index()];
    p.burr_coat = 1.0;
    p.drown_after_s = 1000.0;
    let sc = &mut p.core;
    sc.reserve_cap = 10.0;
    sc.reproduction.surplus_hold_s = crate::DT;
    sc.reproduction.surplus_share = 1.0;
    sc.reproduction.gestation_s = gestation_ticks * crate::DT;
    let mut f = Fauna::new(c);
    assert!(f.apply(&w, Command::IntroduceFounderOnFace { site: MOTHER_AT, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 0.0 }));
    let m = f.animals()[0].id;
    still(&mut f, m, 0.0);
    (w, flora, f, m)
}

/// Step until a body is born (bounded); its id.
fn until_born(w: &World, flora: &mut Flora, f: &mut Fauna) -> u64 {
    let n = f.animals().len();
    for _ in 0..40 {
        f.step_with(w, flora, 1);
        if f.animals().len() > n {
            return f.animals().last().unwrap().id;
        }
    }
    panic!("fixture: no birth in 40 ticks");
}

/// One face east, pose and site together (a between-ticks edit).
fn step_east(f: &mut Fauna, id: u64) {
    let mut a = animal_mut(f, id);
    a.pose.x += VOXEL_M;
    a.site.x += 1;
}

/// **A newborn carries no burrs on its birth tick and does from the next** (the burr pass
/// passes a pending spawn by). A row of springturf donors at pickup 1 and the lineage's
/// coat 1; a still mother at its west end gives birth. A carrier picks a burr up stepping
/// from one face onto a donor's after the pass has seen it once (flora's carrier marks), so
/// the newborn is moved one face east before each tick after its birth: seen first on the
/// tick after its birth, it picks up on the second; seen on its birth tick it would pick up
/// on the first; passed by on the next tick too it would only on the third.
#[test]
fn a_newborn_skips_the_burrs_on_its_birth_tick_and_carries_from_the_next() {
    let mut pc = FloraConfig::default();
    pc.springturf.burr_pickup = 1.0;
    let (w, mut flora, mut f, _) = mother_scene(4.0, pc.clone());
    for x in 2..20u32 {
        let site = Site { x, y: SURFACE_Y, z: 6 };
        assert!(flora.apply(&w, FloraCommand::SeedOnFace { site, species: Plant::Springturf, wood: pc.springturf.wood_max }));
    }
    let born = until_born(&w, &mut flora, &mut f);
    let carries = |flora: &Flora| flora.burrs().iter().any(|b| b.carrier == born);
    assert!(crate::step::grounded(&animal(&f, born)), "fixture: the newborn stands on the ground");
    assert!(!carries(&flora), "nothing on its birth tick");
    let mut first = None;
    for k in 1..=4 {
        step_east(&mut f, born);
        f.step_with(&w, &mut flora, 1);
        if carries(&flora) {
            first = Some(k);
            break;
        }
    }
    assert_eq!(first, Some(2), "the first burr on the second tick after its birth");
}

/// **A newborn is not in its birth tick's deaths pass** (its drown count starts on its first
/// full tick). Mother and newborn stand in water over both their drown depths (drowning
/// only after 1000 s, so nobody dies): the mother's count rises every tick; the newborn's is
/// 0 after its birth tick and 1 after the next.
#[test]
fn a_newborn_is_not_in_its_birth_ticks_deaths_pass() {
    let (mut w, mut flora, mut f, m) = mother_scene(4.0, FloraConfig::default());
    for y in SURFACE_Y + 1..SURFACE_Y + 6 {
        let v3 = VOXEL_M.powi(3);
        assert!(w.apply(cubarium_voxel::Command::AddWater { x: i64::from(MOTHER_AT.x), y, z: MOTHER_AT.z, volume_m3: v3 }) > 0.0);
    }
    let born = until_born(&w, &mut flora, &mut f);
    let counted = |f: &Fauna, id| animal(f, id).mobility.submerged_ticks;
    let mother_at_birth = counted(&f, m);
    assert!(mother_at_birth > 0, "fixture: the mother stands under water");
    assert_eq!(counted(&f, born), 0, "the birth tick's deaths pass did not see the newborn");
    f.step_with(&w, &mut flora, 1);
    assert_eq!(counted(&f, m), mother_at_birth + 1);
    assert_eq!(counted(&f, born), 1, "from its first full tick it is counted");
}

// ------------------------------------------------------------------ departures together

/// **Bodies dying together on one face** (the deaths' lane, `depart`): a gestating mother,
/// a host carrying a lanternjaw rider and a third body, all due to die of age on the same
/// tick on one face; the rider has life left. Each of the three departs once; every open
/// gestation among them (the browsers all conceive at once here) fails once and its loss is
/// respired; the rider survives, freed; the
/// books of both layers close; and 1 and 4 threads give the same bodies.
#[test]
fn bodies_dying_together_on_one_face_depart_once_free_the_rider_and_close_the_books() {
    let run = |threads: usize| {
        let (w, mut flora, mut f, m) = mother_scene(400.0, FloraConfig::default());
        let mut others = Vec::new();
        for (founder, stores) in [(Founder::Browser, StartingStores::FULL), (Founder::Browser, StartingStores::FULL), (LJ, StartingStores { body: 0.08, reserve: 0.3 })] {
            assert!(f.apply(&w, Command::IntroduceFounderOnFace { site: MOTHER_AT, founder, stores, heading_rad: 0.0 }));
            let id = f.animals().last().unwrap().id;
            still(&mut f, id, 0.0);
            others.push(id);
        }
        let (host, third, rider) = (others[0], others[1], others[2]);
        animal_mut(&mut f, rider).attached = Some(Attachment { host });
        for _ in 0..3 {
            f.step_with(&w, &mut flora, threads);
        }
        assert!(animal(&f, m).reproduction.escrow.is_some_and(|e| e.organic > 0.0), "fixture: the mother is gestating");
        assert_eq!(animal(&f, rider).attached.map(|a| a.host), Some(host), "fixture: the rider is on its host");
        for id in [m, host, third] {
            let mut a = animal_mut(&mut f, id);
            a.lifespan_ticks = a.age_ticks + 1;
        }
        let scale = f.view().organic();
        let open = [m, host, third].iter().filter(|&&id| animal(&f, id).reproduction.escrow.is_some()).count() as u64;
        let (failed, respired, freed, deaths) = (f.ledger.gestations_failed, f.ledger.respired_gestation_out, f.ledger.riders_freed, f.ledger.deaths);
        f.step_with(&w, &mut flora, threads);
        for id in [m, host, third] {
            assert!(f.view().animal(id).is_none(), "body {id} died ({threads} threads)");
        }
        assert_eq!(f.ledger.deaths - deaths, 3, "three deaths, once each");
        assert_eq!(f.ledger.gestations_failed - failed, open, "each open gestation failed once");
        assert!(f.ledger.respired_gestation_out > respired, "its loss respired");
        let r = animal(&f, rider);
        assert!(r.attached.is_none(), "the rider is freed");
        assert_eq!(f.ledger.riders_freed - freed, 1, "freed once");
        // The ledger's expectation is a difference of flows the size of what the dead held
        // (about 450 here against 0.2 left), so its rounding is relative to that, not to
        // what is left.
        let v = f.view();
        let (held, want) = (v.organic(), v.ledger.expected_organic());
        assert!((held - want).abs() <= 1e-12 * scale, "fauna organic {held} against {want}");
        let fv = flora.view();
        for (got, want, what) in [(fv.organic(), fv.ledger.expected_organic(), "organic"), (fv.mineral(), fv.ledger.expected_mineral(), "mineral")] {
            assert!((got - want).abs() <= 1e-11 * got.abs().max(1.0), "flora {what}: {got} against {want}");
        }
        f.save()
    };
    assert_eq!(run(1), run(4), "1 and 4 threads give the same layer");
}

// ------------------------------------------------------------------ the split tick

/// A colony on a crowned vaulttree (colony_fix_tests' fixture) and a browser beside it.
fn colony_scene() -> (World, Flora, Fauna, u64, u64) {
    use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material};
    let mut world = World::empty(VoxelConfig { width: 40, height: 64, depth: 16, voxel_m: 0.25, ..VoxelConfig::default() });
    for z in 0..16 {
        for x in 0..40 {
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let mut fc = FloraConfig::default();
    fc.vaulttree.fruit_per_s = 0.0;
    fc.vaulttree.fruit_cap = 0.0;
    let mut flora = Flora::new(fc);
    let wood = flora.config().species(Plant::Vaulttree).wood_max;
    assert!(flora.apply(&world, FloraCommand::Seed { x: 20, z: 8, species: Plant::Vaulttree, wood }));
    let host = crate::larva::LarvaHost::Stand(flora.view().stands[0].id);
    let mut config = FaunaConfig::default();
    config.colony.attack_m2_per_h = 0.0;
    config.colony.worker_death_per_s = 0.0;
    config.colony.sap_workers_per_m2 = 0.0;
    config.colony.swarm_per_h = 0.0;
    let scale = crate::COMMON_MASS_SCALE / config.founder(Founder::Loftstrider).mass_scale;
    config.founders[Founder::Loftstrider.index()].scale_mass(scale);
    let start = crate::colony::ColonyStart { workers: config.colony.world_found_workers, pool_workers: 0.0 };
    let mut fauna = Fauna::new(config);
    let colony = fauna.introduce_colony(&world, &flora, host, start).expect("a colony on a crowned tree");
    assert!(fauna.apply(&world, Command::IntroduceFounder { x: 8, z: 8, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 0.0 }));
    let other = fauna.animals().last().unwrap().id;
    still(&mut fauna, other, 0.0);
    fauna.settle();
    (world, flora, fauna, colony, other)
}

/// **An anchored colony is out of the bodies between the split tick's parts and back after
/// it, a tick older** (set aside in `begin`, put back for its own phase in the births).
/// Between `begin_tick` and `read_tick` the roster reads (no panic) without the colony and
/// with the browser a tick older; after `finish_tick` the colony is back, exactly one tick
/// older, and the components are the roster again. Then three whole steps with births on
/// and three with births off: one tick of age a tick each time (put back twice would age it
/// twice; never put back would leave it out).
#[test]
fn an_anchored_colony_is_out_between_the_parts_and_back_a_tick_older() {
    let (w, mut flora, mut f, colony, other) = colony_scene();
    assert!(crate::anchored(&animal(&f, colony)), "fixture: the colony is anchored");
    let age = |f: &Fauna, id| animal(f, id).age_ticks;
    let (c0, o0) = (age(&f, colony), age(&f, other));
    let t = f.begin_tick(&w, &mut flora);
    assert!(f.animals().iter().all(|a| a.id != colony), "between the parts the colony is out of the roster");
    assert!(f.view().animal(colony).is_none(), "and out of the view");
    assert_eq!(age(&f, other), o0 + 1, "the roster shows begin's maintenance");
    f.read_tick(&t, &w, &flora, None, 1);
    f.finish_tick(t, &w, &mut flora);
    assert_eq!(age(&f, colony), c0 + 1, "back after the tick, one tick older");
    assert!(f.bodies_agree(), "the components are the roster after the split tick");
    for births in [true, false] {
        f.set_births_enabled(births);
        for _ in 0..3 {
            let before = age(&f, colony);
            f.step_with(&w, &mut flora, 1);
            assert_eq!(age(&f, colony), before + 1, "a tick of age a tick (births {births})");
        }
    }
}

/// Three walking and feeding bodies on the plain (no anchored body), for the split tick.
fn walkers() -> (World, Flora, Fauna) {
    let w = clock_off(21);
    let flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(FaunaConfig::default());
    f.set_births_enabled(false);
    for (k, founder) in [Founder::Browser, Founder::Seedporter, Founder::Browser].into_iter().enumerate() {
        let id = introduce(&mut f, &w, founder, StartingStores::FULL);
        place(&mut f, id, 2.0 + 3.0 * k as f64, LANE_Z, EAST);
        drive(&mut f, id, 0.6, true);
    }
    f.settle();
    (w, flora, f)
}

/// **Between the split tick's parts the roster is readable and is the components; the
/// split tick saves what a whole step saves.** Three moving bodies: after `begin_tick` the
/// roster reads through the core (a stale roster with the components ahead would be a
/// debug panic there), equals the components, and shows `begin`'s writes (each body a tick
/// older); `read_tick` and `finish_tick` then leave the layer a whole step's twin saves.
#[test]
fn between_the_split_ticks_parts_the_roster_is_the_components_and_the_tick_is_a_whole_step() {
    let (w, mut flora, mut f) = walkers();
    let (_, mut flora2, mut twin) = walkers();
    for _ in 0..4 {
        let ages: Vec<u64> = f.animals().iter().map(|a| a.age_ticks).collect();
        let t = f.begin_tick(&w, &mut flora);
        let between: Vec<u64> = f.animals().iter().map(|a| a.age_ticks).collect();
        assert_eq!(between, ages.iter().map(|a| a + 1).collect::<Vec<_>>(), "the roster shows begin's maintenance");
        assert!(f.bodies_agree(), "between the parts the roster is the components");
        f.read_tick(&t, &w, &flora, None, 1);
        f.finish_tick(t, &w, &mut flora);
        twin.step_with(&w, &mut flora2, 1);
        assert_eq!(f.save(), twin.save(), "the split tick is a whole step");
    }
}

// ------------------------------------------------------------------ the whole-roster syncs

/// **A tick scatters the roster into the components only after a between-ticks write, and
/// then once** (S8a: no tick stage writes the roster; it is gathered at the frozen points).
/// A mother giving birth and a body dying of age in the window, two threads: no scatter in
/// six ticks with no write between them, while the frozen points gather; one between-ticks
/// write (a body moved through `&mut Fauna`) costs exactly one scatter in the next tick, and
/// the tick sees the moved body.
///
/// ECS-S8b: roster mode is deleted, so a between-ticks write (`Fauna::body_mut`, a lane)
/// writes the body's component and the roster together and the next tick scatters nothing;
/// the "one scatter for the write" expectation becomes none, and the tick still sees the
/// moved body.
#[cfg(feature = "profile")]
#[test]
fn a_tick_scatters_only_after_a_between_ticks_write_and_then_once() {
    use cubarium_voxel::profile::{count, Count};
    let (w, mut flora, mut f, m) = mother_scene(4.0, FloraConfig::default());
    assert!(f.apply(&w, Command::IntroduceFounder { x: 20, z: 6, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 0.0 }));
    let old = f.animals().last().unwrap().id;
    still(&mut f, old, 0.0);
    {
        let mut a = animal_mut(&mut f, old);
        a.lifespan_ticks = a.age_ticks + 4;
    }
    f.step_with(&w, &mut flora, 2);
    let (s0, g0, n0) = (count(Count::FaunaScatters), count(Count::FaunaGathers), f.animals().len());
    for _ in 0..6 {
        f.step_with(&w, &mut flora, 2);
    }
    assert!(f.view().animal(old).is_none() && f.animals().len() >= n0, "fixture: a death and a birth in the window");
    assert_eq!(count(Count::FaunaScatters) - s0, 0, "no scatter without a between-ticks write");
    assert!(count(Count::FaunaGathers) > g0, "the frozen points gather");
    let x = animal(&f, m).pose.x + 2.0;
    animal_mut(&mut f, m).pose.x = x;
    let s1 = count(Count::FaunaScatters);
    f.step_with(&w, &mut flora, 2);
    assert_eq!(count(Count::FaunaScatters) - s1, 0, "ECS-S8b: no scatter for the write (it went to the components in its lane)");
    assert!((animal(&f, m).pose.x - x).abs() < 0.5, "the tick saw the moved body");
    let s2 = count(Count::FaunaScatters);
    f.step_with(&w, &mut flora, 2);
    assert_eq!(count(Count::FaunaScatters) - s2, 0, "and none after");
}

// ------------------------------------------------------------------ ASTRA-FIX-1 R1

/// **The owner's snapshot encoder saves the extensions** (ASTRA-FIX-1 R1: it took the core
/// by deref and wrote the core alone). A layer read from a save whose trailer carries an
/// extension no codec here knows holds its bytes pending; `snapshot::encode` on the owner
/// writes them back, byte for byte, and `encode_core_only` is the core's envelope alone.
#[test]
fn the_owners_snapshot_encoder_keeps_a_pending_extension() {
    let (_w, f, _) = three_bodies();
    let core = crate::snapshot::encode_core_only(&f);
    let mut bytes = core.clone();
    bytes.extend(postcard::to_stdvec(&vec![("zz-other".to_string(), vec![1u8, 2, 3])]).unwrap());
    let loaded = Fauna::load(&bytes).expect("a layer with an unknown extension loads");
    assert_eq!(crate::snapshot::encode(&loaded), bytes, "the encoder writes the pending extension back");
    assert_eq!(crate::snapshot::encode_core_only(&loaded), core, "the core-only encoder does not");
}
