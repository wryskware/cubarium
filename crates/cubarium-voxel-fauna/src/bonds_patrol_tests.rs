//! **BONDS-PATROL** (Wrysk 2026-12-04: "yah reserves dont generally correspond to how hungry
//! something is. definitely 1"): a hungry Veilhound (its stomach at its appetite's line, its
//! reserve full) leaves its den and patrols; a fed one rests; a hungry one is not put to sleep
//! by its rhythm, and a sleeper wakes when its stomach falls to its appetite's line. Every
//! number a case relies on is read from the config or set by the case.

use super::*;

/// The patrol's least hop and wait, set for these cases.
const HOP_M: f64 = 2.0;

fn patrol_config() -> FaunaConfig {
    let mut c = config();
    c.hunt.patrol = true;
    c.hunt.patch_min_hop_m = HOP_M;
    c.hunt.patch_wait_s = 2.0;
    c
}

/// Hound `id` fed: latches off, stomach at its full line, reserve full.
fn feed_full(f: &mut Fauna, id: u64) {
    let gut = f.config.founder(CH).gut;
    let cap = f.config.founder(CH).core.reserve_of(animal(f, id).body);
    let mut a = animal_mut(f, id);
    a.eating = false;
    a.emergency = false;
    a.reserve = cap;
    a.stomach.pools[crate::Food::Carrion.index()].organic = gut.full_tolerance * gut.capacity(a.body);
}

/// Hound `id` hungry, not starving: stomach empty, reserve full (no emergency).
fn hungry_full_reserve(f: &mut Fauna, id: u64) {
    let cap = f.config.founder(CH).core.reserve_of(animal(f, id).body);
    let mut a = animal_mut(f, id);
    a.emergency = false;
    a.reserve = cap;
    a.stomach = crate::Stomach::default();
}

fn den_centre(f: &Fauna, id: u64) -> (f64, f64) {
    crate::pack::centre(f.den_of(id).expect("a den"), VOXEL_M)
}

fn from_den(f: &Fauna, id: u64) -> f64 {
    let (x, z) = den_centre(f, id);
    let a = animal(f, id);
    let (dx, dz) = crate::pose::wrapped_delta(a.pose.x, a.pose.z, x, z, cubarium_voxel::WrapM::ring(RING, f64::INFINITY));
    (dx * dx + dz * dz).sqrt()
}

/// **A hungry hound leaves a fed packmate resting at the den.** A pack of two at its den, no
/// prey: one fed (it rests), one hungry with a full reserve. Over 60 s the hungry one's patrol
/// runs and it gets farther from the den than twice the follow radius; the fed one stays within
/// the den radius.
#[test]
fn a_hungry_hound_leaves_its_resting_packmate_and_patrols() {
    let w = arena(31);
    let mut flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(patrol_config());
    let hs = pack(&mut f, &w, 2);
    let (h, mate) = (hs[0], hs[1]);
    let (dx, dz) = den_centre(&f, h);
    place(&mut f, h, dx, dz, EAST);
    place(&mut f, mate, dx + 0.5, dz, WEST);
    hungry_full_reserve(&mut f, h);
    feed_full(&mut f, mate);
    let pk = f.config.founder(CH).pack.expect("a pack table");
    let mut far = 0.0f64;
    let mut mate_far = 0.0f64;
    for _ in 0..ticks_s(60.0) {
        // The fed one stays fed (its full stomach would drain into a full reserve slowly anyway).
        feed_full(&mut f, mate);
        f.step_with(&w, &mut flora, 1);
        far = far.max(from_den(&f, h));
        mate_far = mate_far.max(from_den(&f, mate));
    }
    let a = animal(&f, h);
    assert!(!a.emergency, "fixture: hungry, not starving");
    assert!(f.ledger.hunt_wait_samples + f.ledger.hunt_travel_samples > 0, "its patrol ran");
    assert!(far > 2.0 * pk.follow_radius_m, "it went out over its ground: at most {far:.2} m from the den (follow radius {})", pk.follow_radius_m);
    assert!(mate_far <= pk.den_radius_m, "the fed packmate rests at the den: {mate_far:.2} m");
}

/// A pack of two founded at midnight on the fixture's plain (the clock on, held at its hour),
/// the Veilhound diurnal there so the hour is out of its phase; every lineage but the
/// Veilhound's awake as in [`config`]. The hounds' ids.
fn night_pack() -> (World, Flora, Fauna, Vec<u64>) {
    let w = super::fixture::at_hour(0.0, 37);
    let mut c = config();
    c.founders[CH.index()].active = Activity::Diurnal;
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    let den = Site { x: 8, y: SURFACE_Y, z: 6 };
    f.found_group(&w, den, CH, super::fixture::HUNTING, 0.0, 2).first().copied().expect("a Veilhound pack");
    let teachers = f.config.teachers;
    let mut ids: Vec<u64> = f.animals().iter().filter(|a| a.founder == Some(CH) && crate::test_social::founded_hound(a)).map(|a| a.id).collect();
    ids.sort_unstable();
    for &id in &ids {
        f.controllers.set(id, crate::controller::heuristic(CH, teachers));
    }
    (w, Flora::new(FloraConfig::default()), f, ids)
}

/// **Out of its phase, its stomach decides whether it sleeps.** Midnight for a diurnal
/// Veilhound: the fed one (full stomach, full reserve) is asleep after a second; the hungry one
/// (empty stomach, full reserve: no emergency) is awake with its eating latch on. Then the
/// sleeper's stomach is emptied: within a second it is awake with its eating latch on, its
/// emergency latch still off (its reserve full). Rejects a rule that reads hunger off the
/// reserve (both would sleep) and one that keeps a hound up whatever its stomach.
#[test]
fn off_phase_a_fed_hound_sleeps_and_a_hungry_one_stays_up_and_an_emptied_sleeper_wakes() {
    let (w, mut flora, mut f, hs) = night_pack();
    let (fed, hungry) = (hs[0], hs[1]);
    feed_full(&mut f, fed);
    hungry_full_reserve(&mut f, hungry);
    assert!(f.config.founder(CH).gut.s_start(0.0) > 0.0, "fixture: an empty stomach is under the appetite line");
    for _ in 0..u64::from(crate::TICK_HZ) {
        // The fed one is kept fed (a full reserve would hold its stomach anyway).
        feed_full(&mut f, fed);
        animal_mut(&mut f, hungry).stomach = crate::Stomach::default();
        f.step_with(&w, &mut flora, 1);
    }
    let (a, b) = (animal(&f, fed), animal(&f, hungry));
    assert_eq!(a.state, crate::State::Asleep, "the fed hound sleeps out of its phase");
    assert_ne!(b.state, crate::State::Asleep, "the hungry hound stays up");
    assert!(b.eating && !b.emergency, "hungry by its stomach, not starving: eating {} emergency {}", b.eating, b.emergency);
    // The sleeper's stomach empties: it wakes.
    animal_mut(&mut f, fed).stomach = crate::Stomach::default();
    let mut woke = false;
    for _ in 0..u64::from(crate::TICK_HZ) {
        f.step_with(&w, &mut flora, 1);
        let a = animal(&f, fed);
        if a.state != crate::State::Asleep && a.eating {
            woke = true;
            break;
        }
    }
    assert!(woke, "the emptied sleeper wakes with its eating latch on");
    assert!(!animal(&f, fed).emergency, "its emergency latch stays off (its reserve is full)");
}
