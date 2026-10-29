//! **STILL-REST-3/4, independent checks** (the test-author pass, written from the brief's
//! requirements, not from the implementer's tests): a bellwing's sip at a bloomcrown beneath a
//! sward is booked to that bloomcrown (its pollinator visit and its sip kind), a given-up nest
//! face is shunned for exactly its lineage's `nest_shun_s` and taken again after, and a body
//! that gave up the nearest nest face takes the next fitting one and lays there.
//!
//! A child of `flight_tests`, sharing its fixtures (0.25 m voxels, soil at `y = 1..=2`).
//! Every timing is set explicitly in the case; no shipped number is asserted.

use super::*;
use cubarium_voxel_flora::FaceLayer;

/// **A sip at the bloomcrown beneath a sward books its visit and its kind to that
/// bloomcrown** (requirement 1). A springturf holds the face's top place and a bloomcrown in
/// flower grows beneath it (`FaceLayer::Under`), the face's only nectar. A hungry bellwing at
/// the bloomcrown's flower head sips there: the sward's crop gets no visit, the bloomcrown's
/// gets exactly one (its arrival; later sips at the same bloom are no new visit), and every
/// sip is booked as a bloomcrown sip.
///
/// Catches: the visit booked by site alone (to the face's top plant, which is not in flower,
/// so to nobody), and the sip kind read off the top plant (a springturf, "other").
#[test]
fn an_understorey_sip_books_its_visit_and_its_kind_to_the_bloomcrown_beneath() {
    let mut world = plain_with(config(16, 20, 8, clock_at(12.0)));
    let mut fc = nectar_flora();
    fc.groundcover_field = false;
    // Its flowers held open for the fixture, so a visit can be booked.
    fc.bloomcrown.flower_s = 1e9;
    let mut flora = Flora::new(fc);
    let site = full_stand(&mut flora, &world, Plant::Springturf, 8, 4);
    let wood = 0.23 * flora.config().species(Plant::Bloomcrown).wood_max;
    assert!(flora.apply(&world, FloraCommand::SeedBeneath { site, species: Plant::Bloomcrown, wood }), "fixture: the bloomcrown beneath");
    for _ in 0..60 {
        flora.step(&mut world);
    }
    let head = {
        let v = flora.view();
        let top = v.stand_in(site, FaceLayer::Plant).expect("fixture: the sward");
        let under = v.stand_in(site, FaceLayer::Under).expect("fixture: the bloomcrown beneath it");
        assert_eq!((top.species, under.species), (Plant::Springturf, Plant::Bloomcrown), "fixture: the two plants");
        assert_eq!(under.crop.phase, cubarium_voxel_flora::CropPhase::Flower, "fixture: the bloomcrown is in flower");
        assert!(under.nectar > 0.0 && top.nectar == 0.0, "fixture: the nectar is the bloomcrown's alone");
        assert_eq!((top.crop.visits, under.crop.visits), (0, 0), "fixture: no visit yet");
        let cell = v.profile_layers(under).into_iter().filter(|l| l.kind.bears_foliage()).map(|l| l.cell).max().expect("fixture: a flower head");
        (cell + 1) as f64 * V
    };
    let mut c = FaunaConfig::default();
    c.founders[BW.index()].gut.s0 = 0.0;
    let mut fauna = Fauna::new(c);
    let (x, z) = centre(8, 4);
    let id = aloft(&mut fauna, &world, x, z, head + 0.05, EAST, StartingStores::HUNGRY);
    fly(&mut fauna, id, 0.0, 1.0, 0.0);
    steps(&mut fauna, &world, &mut flora, 60);
    let sips = fauna.view().ledger.bites_by_founder_food[BW.index()][Food::Nectar.index()];
    assert!(sips >= 2, "it sips at the bloomcrown more than once: {sips}");
    let v = flora.view();
    let (top, under) = (v.stand_in(site, FaceLayer::Plant).expect("the sward"), v.stand_in(site, FaceLayer::Under).expect("the bloomcrown"));
    assert_eq!(under.crop.visits, 1, "its arrival is one visit, booked to the bloomcrown it drank from");
    assert_eq!(top.crop.visits, 0, "none to the sward above it");
    let kinds = fauna.view().ledger.sips_by_kind;
    assert_eq!(kinds[crate::SipKind::Bloomcrown.index()], sips, "every sip is a bloomcrown sip: {kinds:?}");
    assert_eq!(kinds[crate::SipKind::OtherStand.index()], 0, "none is booked to the sward's kind: {kinds:?}");
}

// ------------------------------------------------------------------ the nest give-up and shun

/// A vine on one wall's face: the root face at `y = 3` (too low for a clutch, the fixture's
/// own check below) and the nest face at `y = 4` above it; returns the nest face.
fn vine_on(flora: &mut Flora, world: &World, wall_x: u32, root_x: u32, dir: FaceDir) -> Face {
    let first = Face::new(wall_x, 3, WALL_Z, dir);
    let vine = flora
        .seed_vine(world, VineSeed { root: Site { x: root_x, y: 2, z: WALL_Z }, first, reserve: 100.0, lineage: None })
        .expect("fixture: the vine founder");
    let face = Face::new(wall_x, 4, WALL_Z, dir);
    assert!(flora.cover_face(world, vine, face, 1.0), "fixture: cover {face:?}");
    face
}

/// Long enough for the flight to the open face, so only the barred one is given up.
const GIVE_UP_S: f64 = 5.0;
const RETRY_S: f64 = 3.0;

/// A plain 24 wide with a vine wall at `x = 11` (its nest face `near`, facing west), and a
/// rock barrier the world's whole height at `x = 8`, every `z`: a bellwing at `x = 6` cannot
/// reach `near`. With `far`, a second vine wall at `x = 0` (its nest face facing east), open
/// to the bellwing and farther from it than `near`. A ready bellwing on its own heuristic at
/// `x = 6`, its give-up, retry and shun times set; returns `(world, flora, fauna, id, near,
/// far)`.
fn nest_walls(far: bool, shun_s: f64) -> (World, Flora, Fauna, u64, Face, Option<Face>) {
    let mut world = plain(24, 20, 5);
    rock(&mut world, 11..=11, 1..=12);
    if far {
        rock(&mut world, 0..=0, 1..=12);
    }
    let mut flora = Flora::new(FloraConfig::default());
    let near = vine_on(&mut flora, &world, 11, 10, FaceDir::NegX);
    let far = far.then(|| vine_on(&mut flora, &world, 0, 1, FaceDir::PosX));
    let top = world.config().height - 1;
    rock(&mut world, 8..=8, 1..=top);
    let mut c = nesting(1e6);
    c.founders[BW.index()].flight.as_mut().expect("a flyer").nest_search_m = 4.0;
    let r = &mut c.founders[BW.index()].core.reproduction;
    r.nest_seek_give_up_s = GIVE_UP_S;
    r.nest_retry_s = RETRY_S;
    r.nest_shun_s = shun_s;
    let mut fauna = Fauna::new(c);
    let (x, z) = centre(6, WALL_Z);
    let id = aloft(&mut fauna, &world, x, z, 4.0 * V + 0.05, EAST, StartingStores::FULL);
    let teachers = fauna.config().teachers;
    assert!(fauna.set_controller(id, crate::controller::heuristic(BW, teachers)));
    (world, flora, fauna, id, near, far)
}

/// The face a nest goal pose is aimed at: the goal's x lies off that face's plane.
fn aimed_at(fauna: &mut Fauna, world: &World, flora: &Flora) -> Option<crate::Pose> {
    let i = fauna.animals().len() - 1;
    match crate::step::larva_goal(fauna, i, &world.view(), flora)? {
        crate::step::LarvaGoal::Fly(p) => Some(p),
        crate::step::LarvaGoal::Here(_) => None,
    }
}

/// Steps until the first give-up; returns the tick count it took.
fn to_first_give_up(fauna: &mut Fauna, world: &World, flora: &mut Flora, id: u64) -> usize {
    let set_out = until(fauna, world, flora, 40, |f| f.steer_of(id) == Some(crate::Steer::Nest));
    assert_eq!(fauna.steer_of(id), Some(crate::Steer::Nest), "fixture: it flies for the nest ({set_out} ticks)");
    let limit = (GIVE_UP_S / DT) as usize + 40;
    let n = until(fauna, world, flora, limit, |f| f.nest_seek_tally()[BW.index()].give_ups >= 1);
    assert_eq!(fauna.nest_seek_tally()[BW.index()].give_ups, 1, "fixture: the flight is given up within {limit} ticks (took {n})");
    assert_eq!(fauna.view().ledger.clutches_by_founder[BW.index()], 0, "fixture: no clutch before the give-up");
    n
}

/// **A given-up nest face is shunned for `nest_shun_s`, then taken again** (requirements 4
/// and 5). The bellwing's one nest face lies behind the barrier. Its flight is given up; with
/// a shun of 8 s (past its 3 s retry) it does not fly for the face again for the shun's
/// length, and once the shun is out it flies at the face again within a couple of seconds
/// (and, the face still out of reach, gives that flight up too after its give-up time).
///
/// Catches: a shun that never starts (it flies again as soon as its retry is out), a shun that
/// never ends (it never flies for the face again), and a flight clock that is not reset by
/// the give-up (the next flight would be given up the tick it starts, never steering).
#[test]
fn a_given_up_nest_face_is_shunned_for_its_shun_time_and_then_taken_again() {
    let shun_s = 8.0;
    let (world, mut flora, mut fauna, id, near, _) = nest_walls(false, shun_s);
    let goal = aimed_at(&mut fauna, &world, &flora).expect("fixture: a flight goal");
    assert!((goal.x - f64::from(near.x) * V).abs() < 0.5, "fixture: the goal is the face behind the barrier: {goal:?}");
    to_first_give_up(&mut fauna, &world, &mut flora, id);
    // Inside the shun (a tick short of its end, margin for the reflex's cadence).
    let inside = ((shun_s - 0.25) / DT) as usize;
    let mut flew = Vec::new();
    for t in 0..inside {
        fauna.step(&world, &mut flora);
        if fauna.steer_of(id) == Some(crate::Steer::Nest) {
            flew.push(t);
        }
    }
    assert!(flew.is_empty(), "no nest flight while the face is shunned ({shun_s} s; retry {RETRY_S} s): flew at ticks {:?}", &flew[..flew.len().min(5)]);
    // After it: the face is taken again.
    let after = (2.5 / DT) as usize;
    let n = until(&mut fauna, &world, &mut flora, after, |f| f.steer_of(id) == Some(crate::Steer::Nest));
    assert_eq!(fauna.steer_of(id), Some(crate::Steer::Nest), "once the shun is out it flies for the face again (looked {n} ticks)");
    let limit = (GIVE_UP_S / DT) as usize + 40;
    until(&mut fauna, &world, &mut flora, limit, |f| f.nest_seek_tally()[BW.index()].give_ups >= 2);
    assert_eq!(fauna.nest_seek_tally()[BW.index()].give_ups, 2, "the new flight runs its own give-up time and is given up again");
    let a = animal(&fauna, id);
    assert!(a.pose.x < 8.0 * V, "fixture: the barrier held it: {:?}", a.pose);
}

/// **Shunned, it takes the next fitting nest face and lays there** (requirement 5). The nearer
/// nest face lies behind the barrier; a farther one, on the open side, is free. The bellwing
/// flies first at the nearer, gives it up, and once its retry is out — the nearer still
/// shunned — flies to the farther face and lays its clutch there, on that vine. The control:
/// with no shun (0) it takes the nearer face again after its retry and lays nothing in the
/// same window.
///
/// Catches: a shun that passes over every goal (no clutch), and a shunned face picked again
/// inside its shun (the nearer face again, no clutch).
#[test]
fn shunned_off_the_nearest_nest_face_it_lays_on_the_next() {
    for shun_s in [1e6, 0.0] {
        let (world, mut flora, mut fauna, id, near, far) = nest_walls(true, shun_s);
        let far = far.expect("the second wall");
        let goal = aimed_at(&mut fauna, &world, &flora).expect("fixture: a flight goal");
        let (dn, df) = ((goal.x - f64::from(near.x) * V).abs(), (goal.x - f64::from(far.x + 1) * V).abs());
        assert!(dn < df, "fixture: the first goal is the nearer face, behind the barrier: {goal:?}");
        to_first_give_up(&mut fauna, &world, &mut flora, id);
        let window = ((RETRY_S + 2.0 * GIVE_UP_S) / DT) as usize;
        until(&mut fauna, &world, &mut flora, window, |f| f.view().ledger.clutches_by_founder[BW.index()] >= 1);
        let clutches = fauna.view().ledger.clutches_by_founder[BW.index()];
        if shun_s > 0.0 {
            assert_eq!(clutches, 1, "shunned off the nearer face, it lays on the farther within {window} ticks: at {:?}", animal(&fauna, id).pose);
            let (_, h) = fauna.view().larvae.hosts().next().map(|(k, h)| (*k, h.clone())).expect("the clutch is in the field");
            let face = h.anchor.expect("laid from a vine face");
            assert_eq!((face.x, face.dir), (far.x, far.dir), "on the farther wall's vine: {face:?}");
        } else {
            assert_eq!(clutches, 0, "control: with no shun it takes the nearer face again and lays nothing");
        }
    }
}
