//! Independent checks of the liveness check's "digesting" reason (VEILHOUND-IDLE): a body
//! with its emergency hunger latch on and its eating latch off cannot bite or strike, so
//! standing still is its choice; a body hungry, able to eat and held still all window is
//! still frozen, and a lineage of those still stops the run.
//!
//! Expectations come from that requirement and, for everything the change must not touch,
//! from main's reading (6b70ab18d: `Window::read` was `still_reason_of`, the steer gate,
//! then `sample`; `still_reason_of` is shared with the observatory's stuck rule). Worlds
//! are tiny and never stepped: each test feeds hand-built body readings to the window's
//! per-sample interface (`Window::read`) and, for walkers, writes the displacement the
//! window's movement watch would have recorded. Every threshold is set here explicitly.

use cubarium_voxel::weather::DayMode;
use cubarium_voxel::{Config, World};
use cubarium_voxel_fauna::{Animal, Fauna, FaunaConfig, Founder, MobilityMode, PackMember, State, Steer};
use cubarium_voxel_flora::Flora;

use super::{StageConfig, Window};
use crate::{Sim, SimConfig, habitat};

/// The lineage the pack readings are filed under. The habitat seeder places Veilhound
/// packs only on a covered den, which these tiny rings have no room for, so the bodies are
/// another lineage's dressed as pack adults (`in_pack`, on `Steer::Pack`). The window's
/// counting reads no lineage-specific rule besides the `freezes` flag each reading passes.
const HOUND: Founder = Founder::Blind;
/// Readings per window: one a second for a minute.
const SAMPLES: u64 = 60;

/// A 32-wide authored ring with no night, seeded with exactly these lineage sizes.
fn world(sizes: &[(Founder, usize)]) -> Sim {
    let mut cfg = Config { width: 32, height: 24, depth: 6, ..Config::default() };
    cfg.day.mode = DayMode::Off;
    let mut w: World = crate::scene::authored(cfg);
    let mut flora = Flora::new(Default::default());
    let mut fauna_cfg = FaunaConfig::placeholder();
    fauna_cfg.founding.reference_land_m2 = 0.0;
    fauna_cfg.founding.arrival.mode = cubarium_voxel_fauna::ArrivalMode::AtFounding;
    let mut fauna = Fauna::new(fauna_cfg);
    let mut counts = [0; Founder::COUNT];
    for &(f, n) in sizes {
        counts[f.index()] = n;
    }
    habitat::seed_with_founder_counts(&mut w, &mut flora, &mut fauna, counts);
    let sim = Sim::ambient(w, flora, fauna, SimConfig::with_threads(1));
    for &(f, n) in sizes {
        assert_eq!(bodies_of(&sim, f).len(), n, "fixture seeds {n} {f:?} bodies");
        assert!(bodies_of(&sim, f).iter().all(|&id| sim.fauna().has_controller(id)), "fixture: every {f:?} body driven");
    }
    sim
}

fn bodies_of(sim: &Sim, f: Founder) -> Vec<u64> {
    sim.fauna().view().animals.iter().filter(|a| a.founder == Some(f)).map(|a| a.id).collect()
}

/// Explicit thresholds. Six-body lineages are above `small_lineage_max`, so a frozen one
/// fails rather than becoming a note; a body needs 3 samples before it can be frozen.
fn config() -> StageConfig {
    StageConfig {
        dir: std::path::PathBuf::from("/nonexistent/vh-idle-indep"),
        segment_min: 4,
        check_min: 1,
        keep: 2,
        expect: Vec::new(),
        still: Vec::new(),
        residual_tol: 1e-6,
        small_lineage_max: 2,
        resume_grace_min: 0,
        awake_share_min: 0.25,
        moved_min_voxels: 1.0,
        moved_bodies_min: 2,
        frozen_samples_min: 3,
        fed_rest_hungry_max: 0.5,
        ticks_per_min: 10,
    }
}

/// A body copied out of the sim, awake, resting, still for a minute, on the ground, not
/// carried, hunkered or retracted, with the latches given and no pack.
fn body(sim: &Sim, id: u64, emergency: bool, eating: bool) -> Animal {
    let mut a = *sim.fauna().view().animal(id).expect("alive");
    a.state = State::Resting;
    a.rest = None;
    a.hunkered = false;
    a.attached = None;
    a.mobility.mode = MobilityMode::Ground;
    a.mobility.retract_ticks = 0;
    a.eating = eating;
    a.emergency = emergency;
    a.pack = None;
    a.still_ticks = 60 * u64::from(cubarium_voxel_fauna::TICK_HZ);
    a
}

/// A pack adult (not a pup) of pack 1.
fn in_pack(mut a: Animal) -> Animal {
    a.pack = Some(PackMember { pack: 1, pup: false, calling_ticks: 0 });
    a
}

fn asleep(mut a: Animal) -> Animal {
    a.state = State::Asleep;
    a
}

/// Walking: not still at any reading.
fn walking(mut a: Animal) -> Animal {
    a.state = State::Walking;
    a.still_ticks = 0;
    a
}

/// What the movement watch records for a body that walked `voxels` off its start.
fn walked(w: &mut Window, f: Founder, id: u64, voxels: f64) {
    w.moved.insert(id, voxels);
    w.path_m[f.index()] += voxels;
}

/// The verdict's failure line for a frozen lineage ("<name> frozen: ... no bites").
fn frozen_line(f: Founder) -> String {
    format!("{} frozen:", f.name())
}

/// **The excuse needs both latches, and nothing else changes.** One body read at every
/// sample of a window, resting and still, off any pack, on a plain steer. Main's reading
/// (still_reason_of: a body is exposed while it wants food, eating or emergency latch on)
/// gives: both off = sated, excused; eating on (either emergency) = hungry and held. The
/// change adds exactly one excuse: emergency on with eating off. A pack adult on its pack's
/// steer is excused by main only while its emergency latch is off (an emergency starts a
/// hunt), so emergency + eating on the pack steer stays held.
#[test]
fn vhi_the_digesting_excuse_needs_emergency_on_and_eating_off() {
    let sim = world(&[(HOUND, 1)]);
    let id = bodies_of(&sim, HOUND)[0];
    let cfg = config();
    // (emergency, eating, in pack, expected (held, excused) per sample, expected hungry rest)
    let cases = [
        (false, false, false, (0, 1), 0, "fed, both latches off: sated, as on main"),
        (true, false, false, (0, 1), 0, "digesting: excused (the new reason)"),
        (false, true, false, (1, 0), 1, "eating latch on: hungry and held, as on main"),
        (true, true, false, (1, 0), 1, "both latches on: hungry and held, as on main"),
        (false, true, true, (0, 1), 0, "a pack adult held by its pack, not in emergency: excused, as on main"),
        (true, true, true, (1, 0), 1, "a pack adult in emergency, eating latch on: held, as on main"),
        (true, false, true, (0, 1), 0, "a pack adult digesting at its carcass: excused (the new reason)"),
    ];
    for (emergency, eating, pack, (held, excused), hungry_rest, what) in cases {
        let mut a = body(&sim, id, emergency, eating);
        if pack {
            a = in_pack(a);
        }
        let steer = if pack { Steer::Pack } else { Steer::Rest };
        let mut w = Window::open(&sim);
        for _ in 0..SAMPLES {
            w.read(HOUND, &a, Some(steer), false, false);
        }
        assert_eq!(
            w.held.get(&id).copied(),
            Some((HOUND, SAMPLES, held * SAMPLES, excused * SAMPLES)),
            "{what}: (lineage, samples, held, excused)"
        );
        assert_eq!(w.resting_hungry[HOUND.index()], hungry_rest * SAMPLES, "{what}: hungry resting samples");
        assert_eq!(w.frozen_bodies(HOUND, &cfg), held as usize, "{what}: frozen");
    }
    // The reason itself, as documented: the emergency latch on AND the eating latch off.
    let both_off = body(&sim, id, false, false);
    assert_eq!(super::digesting(&both_off), None, "both latches off is fed, not digesting");
    assert_eq!(super::digesting(&body(&sim, id, true, true)), None, "both on is hungry");
    assert_eq!(super::digesting(&body(&sim, id, false, true)), None, "eating alone is hungry");
    assert!(super::digesting(&body(&sim, id, true, false)).is_some(), "emergency on, eating off: digesting");
}

/// **The shared stuck rule is untouched.** The observatory's `still_reason` (and its
/// `still_reason_of`) keeps main's reading: a body awake and still with its emergency latch
/// on wants food, so with no other excuse it has no reason, whatever its eating latch says;
/// on its pack's steer the pack excuse does not cover an emergency.
#[test]
fn vhi_the_shared_still_reason_still_reads_a_digesting_body_as_wanting_food() {
    let sim = world(&[(HOUND, 1)]);
    let id = bodies_of(&sim, HOUND)[0];
    let digesting = body(&sim, id, true, false);
    for steer in [None, Some(Steer::Rest), Some(Steer::Heuristic)] {
        assert_eq!(cubarium_voxel_fauna::still_reason_of(&digesting, steer, false, false), None, "steer {steer:?}");
    }
    assert_eq!(
        cubarium_voxel_fauna::still_reason_of(&in_pack(digesting), Some(Steer::Pack), false, false),
        None,
        "a pack adult in emergency is not held by its pack"
    );
    assert_eq!(cubarium_voxel_fauna::still_reason(sim.fauna(), &digesting), None, "the observatory's rule");
    // The fixture body is excusable in principle: with both latches off main calls it sated.
    assert_eq!(cubarium_voxel_fauna::still_reason_of(&body(&sim, id, false, false), Some(Steer::Rest), false, false), Some("sated"));
}

/// **A truly frozen pack still fails with digesting bodies among it.** Six Veilhounds on
/// their pack's steer, none moved, no bites: `6 - k` of them hungry (emergency and eating
/// latches on) and held still at every reading, `k` digesting. The `6 - k` are frozen
/// bodies; the lineage is not idle by choice (it has frozen bodies) and fewer than
/// `moved_bodies_min` (2) bodies moved, so the run stops. With two digesting bodies, a
/// check that counted them as moved would wrongly reach the 2 it needs.
#[test]
fn vhi_a_frozen_pack_with_digesting_bodies_among_it_still_fails() {
    let sim = world(&[(HOUND, 6)]);
    let ids = bodies_of(&sim, HOUND);
    let cfg = config();
    for k in [1usize, 2] {
        let mut w = Window::open(&sim);
        w.awake[HOUND.index()] = true;
        for _ in 0..SAMPLES {
            for (i, &id) in ids.iter().enumerate() {
                let a = in_pack(body(&sim, id, true, i >= k));
                w.read(HOUND, &a, Some(Steer::Pack), false, false);
            }
        }
        assert_eq!(w.frozen_bodies(HOUND, &cfg), 6 - k, "{k} digesting: the others are frozen");
        let why = w.verdict(&sim, &cfg).expect_err("a frozen pack fails");
        assert!(why.contains(&frozen_line(HOUND)), "{k} digesting: {why}");
        assert!(why.contains("0/6 bodies off their start"), "{k} digesting: no body moved: {why}");
    }
}

/// **A digesting body that walks is a mover, not an excuse for a frozen packmate.** The
/// dusk pack of the failed run with one change: four asleep, one young digesting and
/// walking the whole window (it walked 4 voxels, so it is not held still at any reading),
/// and one hungry (eating latch on), able to eat, held still all window with no bite.
/// Main reads the walker as hungry (its emergency latch is on): still by choice are the 4
/// sleepers, 2 bodies must move, 1 did, and the run stops for the held body. The new
/// reason is a reason to be STILL; it must not also excuse a body that moved and so lower
/// the bar its packmates are held to. Expected as on main: the lineage is frozen.
#[test]
fn vhi_a_digesting_walker_moves_but_does_not_excuse_a_frozen_packmate() {
    let sim = world(&[(HOUND, 6)]);
    let ids = bodies_of(&sim, HOUND);
    let cfg = config();
    let mut w = Window::open(&sim);
    w.awake[HOUND.index()] = true;
    for _ in 0..SAMPLES {
        for (i, &id) in ids.iter().enumerate() {
            let a = match i {
                0..=3 => asleep(in_pack(body(&sim, id, false, false))),
                4 => walking(in_pack(body(&sim, id, true, false))),
                _ => in_pack(body(&sim, id, true, true)),
            };
            w.read(HOUND, &a, Some(Steer::Pack), false, false);
        }
    }
    walked(&mut w, HOUND, ids[4], 4.0);
    assert_eq!(w.frozen_bodies(HOUND, &cfg), 1, "the hungry body held all window is frozen");
    let why = w.verdict(&sim, &cfg).expect_err("one body moved where two must: the held body stops the run");
    assert!(why.contains(&frozen_line(HOUND)), "{why}");
    assert!(why.contains("1/6 bodies off their start (need 2)"), "{why}");
}

/// **The excuse lasts only while the stomach drains.** Two Veilhounds by their carcass,
/// four asleep. Window 1: the two digest for the first half, then their eating latch
/// returns and they stand hungry and still for the second half (emergency still on). Each
/// hungry half-window reading is a hungry rest (2 × 30); not every reading was held, so no
/// body is frozen, and with hungry rest at half the resting samples (the 0.5 limit) the
/// lineage is idle by choice. Window 2: the same two hungry and held at every reading; the
/// digesting in window 1 buys nothing, the two are frozen and the run stops.
#[test]
fn vhi_a_hound_that_stops_digesting_is_frozen_in_the_next_window() {
    let sim = world(&[(HOUND, 6)]);
    let ids = bodies_of(&sim, HOUND);
    let cfg = config();
    let window = |eating_from: u64| {
        let mut w = Window::open(&sim);
        w.awake[HOUND.index()] = true;
        for s in 0..SAMPLES {
            for (i, &id) in ids.iter().enumerate() {
                let a = if i < 4 {
                    asleep(in_pack(body(&sim, id, false, false)))
                } else {
                    in_pack(body(&sim, id, true, s >= eating_from))
                };
                w.read(HOUND, &a, Some(Steer::Pack), false, false);
            }
        }
        w
    };
    let first = window(SAMPLES / 2);
    assert_eq!(first.resting_hungry[HOUND.index()], 2 * SAMPLES / 2, "the hungry half counts as hungry rest");
    assert_eq!(first.frozen_bodies(HOUND, &cfg), 0, "held for half the window: not frozen");
    let ok = first.verdict(&sim, &cfg).expect("digesting then half hungry, the pack asleep: idle");
    assert!(ok.contains(&format!("{} idle", HOUND.name())), "{ok}");
    let second = window(0);
    assert_eq!(second.frozen_bodies(HOUND, &cfg), 2, "hungry and held all window: frozen");
    let why = second.verdict(&sim, &cfg).expect_err("the next window, hungry and held: the run stops");
    assert!(why.contains(&frozen_line(HOUND)), "{why}");
}

/// **Just after a load (no steer source yet).** Main leaves a body with no steer and no
/// excuse that needs none unsampled (its reason is unknown, not absent): a hungry body
/// read with no steer is never sampled, whatever the new reason. A digesting body's excuse
/// reads only its latches, so it may be sampled as excused but is never counted held or
/// as a hungry rest, and never frozen.
#[test]
fn vhi_unread_bodies_after_a_load_are_never_counted_hungry() {
    let sim = world(&[(HOUND, 2)]);
    let ids = bodies_of(&sim, HOUND);
    let cfg = config();
    let mut w = Window::open(&sim);
    for _ in 0..SAMPLES {
        w.read(HOUND, &in_pack(body(&sim, ids[0], true, true)), None, false, false);
        w.read(HOUND, &in_pack(body(&sim, ids[1], true, false)), None, false, false);
    }
    assert!(!w.held.contains_key(&ids[0]), "a hungry body with no steer yet is not sampled");
    if let Some(&(_, n, held, excused)) = w.held.get(&ids[1]) {
        assert_eq!((held, excused), (0, n), "a digesting body with no steer, if sampled, is excused at every sample");
    }
    assert_eq!(w.resting_hungry[HOUND.index()], 0, "no hungry rest counted");
    assert_eq!(w.frozen_bodies(HOUND, &cfg), 0, "nothing frozen");
}

/// main's `Window::read` (6b70ab18d), verbatim: the reference for readings the change must
/// not touch.
fn main_read(w: &mut Window, f: Founder, a: &Animal, steer: Option<Steer>, freezes: bool, lying_up: bool) {
    let reason = cubarium_voxel_fauna::still_reason_of(a, steer, freezes, lying_up);
    if steer.is_none() && reason.is_none() {
        return;
    }
    w.sample(f, a, reason);
}

/// **Other lineages read as on main.** A grazer (Browser) and a glider (Seedporter) over
/// every combination of state, stillness, steer, pack, freeze response and the three latch
/// states main already knew (both off, eating on, both on): the window's per-body tally,
/// state count and hungry rest equal main's reading of the same body. The fourth latch
/// state (emergency on, eating off) is the new excuse and is covered above.
#[test]
fn vhi_grazer_and_glider_readings_match_main_outside_the_new_state() {
    let sim = world(&[(Founder::Browser, 1), (Founder::Seedporter, 1)]);
    let states = [State::Resting, State::Walking, State::Asleep, State::Cropping];
    let steers = [None, Some(Steer::Rest), Some(Steer::Roost), Some(Steer::Patrol), Some(Steer::Pack), Some(Steer::Flee), Some(Steer::Heuristic)];
    let mut compared = 0;
    for f in [Founder::Browser, Founder::Seedporter] {
        let id = bodies_of(&sim, f)[0];
        for (emergency, eating) in [(false, false), (false, true), (true, true)] {
            for state in states {
                for still in [0, 60 * u64::from(cubarium_voxel_fauna::TICK_HZ)] {
                    for steer in steers {
                        for pack in [false, true] {
                            for freezes in [false, true] {
                                let mut a = body(&sim, id, emergency, eating);
                                a.state = state;
                                a.still_ticks = still;
                                if pack {
                                    a = in_pack(a);
                                }
                                let mut new = Window::open(&sim);
                                let mut old = Window::open(&sim);
                                for _ in 0..3 {
                                    new.read(f, &a, steer, freezes, false);
                                    main_read(&mut old, f, &a, steer, freezes, false);
                                }
                                let what = format!("{f:?} e{emergency} eat{eating} {state:?} still{still} {steer:?} pack{pack} freezes{freezes}");
                                assert_eq!(new.held.get(&id), old.held.get(&id), "{what}: tally");
                                assert_eq!(new.states[f.index()], old.states[f.index()], "{what}: states");
                                assert_eq!(new.resting_hungry, old.resting_hungry, "{what}: hungry rest");
                                compared += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(compared, 2 * 3 * 4 * 2 * 7 * 2 * 2, "every combination compared");
}
