//! **BONDS-PATROL** (Wrysk 2026-12-04: "yah reserves dont generally correspond to how hungry
//! something is. definitely 1") and **BONDS-GORGE** (Wrysk 2026-12-05: "gorge then rest like
//! wolves do"): a hungry Veilhound (its stomach at its appetite's line) whose reserve is under
//! its `search_reserve` line leaves its den and patrols; one over the line rests on its empty
//! stomach, as a fed one does; out of its hours one under the line is not put to sleep by its
//! rhythm and a sleeper wakes when its reserve falls under the line, while one over the line
//! sleeps; a hound gorging at a carcass stays up to eat whatever its reserve. Every number a
//! case relies on is read from the config or set by the case.

use super::*;

/// The patrol's least hop and wait, set for these cases.
const HOP_M: f64 = 2.0;
/// The search line (`pack.tactics.search_reserve`) set for these cases, and the reserves a
/// hungry hound is held at just under and over it (hunger at most 0.25: never an emergency).
const LINE: f64 = 0.6;
const UNDER: f64 = LINE - 0.05;
const OVER: f64 = LINE + 0.15;

/// `c` with the search line set to [`LINE`].
fn with_line(mut c: FaunaConfig) -> FaunaConfig {
    c.founders[CH.index()].pack.as_mut().expect("the Veilhound's pack table").tactics.search_reserve = LINE;
    c
}

fn patrol_config() -> FaunaConfig {
    let mut c = config();
    c.hunt.patrol = true;
    c.hunt.patch_min_hop_m = HOP_M;
    c.hunt.patch_wait_s = 2.0;
    with_line(c)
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

/// Hound `id` hungry, not starving: stomach empty, reserve at `share` of its cap (no
/// emergency).
fn hungry_at(f: &mut Fauna, id: u64, share: f64) {
    let cap = f.config.founder(CH).core.reserve_of(animal(f, id).body);
    let mut a = animal_mut(f, id);
    a.emergency = false;
    a.reserve = share * cap;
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

/// A pair at its den, no prey: `h` hungry with its reserve at `share` of its cap (held there
/// and its stomach held empty each tick), its packmate fed. Over 60 s: the farthest each got
/// from the den, and the patrol samples booked.
fn den_watch(share: f64) -> (f64, f64, u64, crate::Pack) {
    let w = arena(31);
    let mut flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(patrol_config());
    let hs = pack(&mut f, &w, 2);
    let (h, mate) = (hs[0], hs[1]);
    let (dx, dz) = den_centre(&f, h);
    place(&mut f, h, dx, dz, EAST);
    place(&mut f, mate, dx + 0.5, dz, WEST);
    hungry_at(&mut f, h, share);
    feed_full(&mut f, mate);
    let pk = f.config.founder(CH).pack.expect("a pack table");
    let mut far = 0.0f64;
    let mut mate_far = 0.0f64;
    for _ in 0..ticks_s(60.0) {
        // The fed one stays fed (its full stomach would drain into a full reserve slowly anyway).
        feed_full(&mut f, mate);
        f.step_with(&w, &mut flora, 1);
        hungry_at(&mut f, h, share);
        far = far.max(from_den(&f, h));
        mate_far = mate_far.max(from_den(&f, mate));
        assert!(!animal(&f, h).emergency, "fixture: hungry, not starving");
    }
    (far, mate_far, f.ledger.hunt_wait_samples + f.ledger.hunt_travel_samples, pk)
}

/// **A hungry hound under its search line leaves a fed packmate resting at the den.** Its
/// reserve just under the line: its patrol runs and it gets farther from the den than twice
/// the follow radius; the fed one stays within the den radius.
#[test]
fn a_hungry_hound_under_its_search_line_leaves_its_resting_packmate_and_patrols() {
    let (far, mate_far, patrol, pk) = den_watch(UNDER);
    assert!(patrol > 0, "its patrol ran");
    assert!(far > 2.0 * pk.follow_radius_m, "it went out over its ground: at most {far:.2} m from the den (follow radius {})", pk.follow_radius_m);
    assert!(mate_far <= pk.den_radius_m, "the fed packmate rests at the den: {mate_far:.2} m");
}

/// **BONDS-GORGE: a hungry hound over its search line rests at the den** in its hours, as its
/// fed packmate does: no patrol, within the den radius. Rejects a stomach-only gate (it would
/// patrol, as the case above does a little lower).
#[test]
fn a_hungry_hound_over_its_search_line_rests_at_the_den() {
    let (far, mate_far, patrol, pk) = den_watch(OVER);
    assert_eq!(patrol, 0, "no patrol for a well-stocked hound");
    assert!(far <= pk.den_radius_m, "the well-stocked hungry hound rests at the den: at most {far:.2} m out");
    assert!(mate_far <= pk.den_radius_m, "the fed packmate rests at the den: {mate_far:.2} m");
}

/// A pack of two founded at midnight on the fixture's plain (the clock on, held at its hour),
/// the Veilhound diurnal there so the hour is out of its phase; every lineage but the
/// Veilhound's awake as in [`config`]. The hounds' ids.
fn night_pack() -> (World, Flora, Fauna, Vec<u64>) {
    let w = super::fixture::at_hour(0.0, 37);
    let mut c = with_line(config());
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

/// **Out of its phase, its stomach and its reserve decide whether it sleeps.** Midnight for a
/// diurnal Veilhound: the fed one (full stomach, full reserve) is asleep after a second; the
/// hungry one under its search line (empty stomach, no emergency) is awake with its eating
/// latch on. Then the sleeper's stomach is emptied with its reserve over the line: it sleeps
/// on for five seconds (BONDS-GORGE: a well-stocked hound rests on an empty stomach). Then its
/// reserve is put under the line: within a second it is awake with its eating latch on, its
/// emergency latch still off. Rejects a rule that reads hunger off the reserve alone (the
/// first hungry one would sleep), one that reads the stomach alone (the well-stocked sleeper
/// would wake) and one that keeps a hound up whatever its stomach.
#[test]
fn off_phase_a_fed_or_well_stocked_hound_sleeps_and_one_under_its_line_stays_up_or_wakes() {
    let (w, mut flora, mut f, hs) = night_pack();
    let (fed, hungry) = (hs[0], hs[1]);
    feed_full(&mut f, fed);
    hungry_at(&mut f, hungry, UNDER);
    assert!(f.config.founder(CH).gut.s_start(0.0) > 0.0, "fixture: an empty stomach is under the appetite line");
    for _ in 0..u64::from(crate::TICK_HZ) {
        // The fed one is kept fed (a full reserve would hold its stomach anyway).
        feed_full(&mut f, fed);
        hungry_at(&mut f, hungry, UNDER);
        f.step_with(&w, &mut flora, 1);
    }
    let (a, b) = (animal(&f, fed), animal(&f, hungry));
    assert_eq!(a.state, crate::State::Asleep, "the fed hound sleeps out of its phase");
    assert_ne!(b.state, crate::State::Asleep, "the hungry hound under its line stays up");
    assert!(b.eating && !b.emergency, "hungry by its stomach, not starving: eating {} emergency {}", b.eating, b.emergency);
    // The sleeper's stomach empties, its reserve over the line: it sleeps on.
    for _ in 0..5 * u64::from(crate::TICK_HZ) {
        hungry_at(&mut f, fed, OVER);
        f.step_with(&w, &mut flora, 1);
        assert_eq!(animal(&f, fed).state, crate::State::Asleep, "a well-stocked hound sleeps on its empty stomach");
    }
    // Its reserve falls under the line: it wakes.
    let mut woke = false;
    for _ in 0..u64::from(crate::TICK_HZ) {
        hungry_at(&mut f, fed, UNDER);
        f.step_with(&w, &mut flora, 1);
        let a = animal(&f, fed);
        if a.state != crate::State::Asleep && a.eating {
            woke = true;
            break;
        }
    }
    assert!(woke, "the emptied sleeper under its line wakes with its eating latch on");
    assert!(!animal(&f, fed).emergency, "its emergency latch stays off");
}

/// **BONDS-GORGE: a hound gorging at a carcass eats on out of its hours, whatever its
/// reserve.** Midnight for a diurnal Veilhound; one with an empty stomach, its eating latch
/// on and its reserve full stands with its mouth on a carcass: over five seconds it never
/// sleeps and its stomach rises. Its packmate, held the same with no carcass under it, is
/// asleep by then (the case's control: the line, not the hour, is what is tested). Rejects
/// a reserve gate that also stops a meal under way.
#[test]
fn off_phase_a_hound_gorging_at_a_carcass_eats_on_with_a_full_reserve() {
    let (w, mut flora, mut f, hs) = night_pack();
    let (eater, control) = (hs[0], hs[1]);
    let (dx, dz) = den_centre(&f, eater);
    place(&mut f, eater, dx, dz, EAST);
    place(&mut f, control, dx - 2.0, dz, WEST);
    let a = animal(&f, eater);
    f.lay_remains(a.site, Founder::Blind, 2.0, 0.0, VOXEL_M).expect("a carcass is laid");
    for id in [eater, control] {
        hungry_at(&mut f, id, 1.0);
        animal_mut(&mut f, id).eating = true;
    }
    let mut stomach = 0.0f64;
    for _ in 0..5 * u64::from(crate::TICK_HZ) {
        hungry_at(&mut f, control, 1.0);
        animal_mut(&mut f, control).eating = true;
        {
            let cap = f.config.founder(CH).core.reserve_of(animal(&f, eater).body);
            animal_mut(&mut f, eater).reserve = cap;
        }
        f.step_with(&w, &mut flora, 1);
        let a = animal(&f, eater);
        assert_ne!(a.state, crate::State::Asleep, "the gorging hound stays up");
        stomach = stomach.max(a.stomach.organic());
    }
    assert!(stomach > 0.0, "it eats at the carcass");
    assert_eq!(animal(&f, control).state, crate::State::Asleep, "control: a well-stocked hound with no carcass sleeps");
}
