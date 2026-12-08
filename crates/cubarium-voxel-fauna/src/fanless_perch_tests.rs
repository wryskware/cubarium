//! **BELLWING-T1: a perched bellwing casts no fan, and does exactly what it did.** The
//! hover-sip teacher answers every perched observation before it reads its fan (the hold,
//! the sip, the downpour's stop, the perched take-off), and a perched body whose last answer
//! was rest (resting fed, rained in, waiting out a take-off) replans every tick, so it cast
//! the 45-ray fan every tick for nothing. The windows now observe such a body without it.
//!
//! The law: the world stepped with the fan skipped is the world stepped with it cast, tick
//! by tick (every body, every steer readout, every controller's memory, the books), at one
//! thread and at four; and the fans cast fall to none while every bellwing is perched. The
//! scene puts two fed bellwings down on a plain, then ends one's rest by emptying its
//! stomach and sends a moving body at the other: both must take off (a case where nothing
//! takes off would pass vacuously), on the same tick in both arms. A child of `step`.

use super::predation_fixture::*;
use super::windows::FANLESS_OFF;
use crate::body::fan_casts;
use crate::{Activity, Animal, Command, Fauna, FaunaConfig, Food, Founder, MobilityMode, Pose, StartingStores, Steer};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Flora, FloraConfig};

const BW: Founder = Founder::Bellwing;
const NORTH: f64 = 0.0;
/// The ticks the case runs: the birds come down, rest, and each is roused.
const TICKS: u64 = 160;
/// The tick B's stomach is emptied (its rest ends at the next latch check).
const HUNGRY_AT: u64 = 60;
/// The tick the moving body starts closing on A.
const LOOM_FROM: u64 = 100;
const A_X: f64 = 2.0;
const B_X: f64 = 7.0;

/// The default tables with remote senses read every tick and both lineages always awake.
fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.perception.remote_hz = f64::from(crate::TICK_HZ);
    c.founders[BW.index()].active = Activity::Always;
    c.founders[Founder::Browser.index()].active = Activity::Always;
    c
}

/// A fed bellwing (its stomach full, its eating latch off) `up_m` over the plain at `x`, on
/// its own heuristic.
fn fed_bellwing(fauna: &mut Fauna, world: &World, x: f64, up_m: f64) -> u64 {
    assert!(fauna.apply(
        world,
        Command::IntroduceAloft { pose: Pose { x, z: LANE_Z, heading_rad: NORTH, y_m: SURFACE_M + up_m }, founder: BW, stores: StartingStores::FULL },
    ));
    let id = fauna.view().ledger.births - 1;
    let teachers = fauna.config().teachers;
    assert!(fauna.set_controller(id, crate::controller::heuristic(BW, teachers)));
    let k = fauna.config().founder(BW).gut.capacity(animal(fauna, id).body);
    let mut a = animal_mut(fauna, id);
    a.stomach = crate::Stomach::default();
    a.stomach.pools[Food::Nectar.index()] = crate::Taken { organic: k, mineral: 0.0, energy: 0.0 };
    a.eating = false;
    id
}

/// What one tick left: every body, each bellwing's steer readout, every controller's memory.
#[derive(Debug, PartialEq)]
struct Tick {
    animals: Vec<Animal>,
    steers: Vec<Option<Steer>>,
    memories: String,
}

/// The case at `threads`, the fan skipped (`fanless`) or cast: each tick's record, the fans
/// cast per tick (one thread only), and the books.
fn run(threads: usize, fanless: bool) -> (Vec<Tick>, Vec<u64>, crate::FaunaLedger, (u64, u64)) {
    FANLESS_OFF.with(|c| c.set(!fanless));
    let world = clock_off(11);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(config());
    let a = fed_bellwing(&mut fauna, &world, A_X, 0.3);
    let b = fed_bellwing(&mut fauna, &world, B_X, 0.3);
    // The body that will loom over A: a browser held still on its own controller, out of
    // A's loom range, until it is walked in.
    let g = introduce(&mut fauna, &world, Founder::Browser, StartingStores::FULL);
    place(&mut fauna, g, A_X + 4.0, LANE_Z, WEST);
    drive(&mut fauna, g, 0.0, false);
    fan_casts::take();
    let mut ticks = Vec::new();
    let mut casts = Vec::new();
    for t in 0..TICKS {
        if t == HUNGRY_AT {
            let mut body = animal_mut(&mut fauna, b);
            body.stomach = crate::Stomach::default();
        }
        if t >= LOOM_FROM {
            // Closing on A along the lane, fast enough to reach it within the loom time.
            let x = (A_X + 4.0 - 0.1 * (t - LOOM_FROM) as f64).max(A_X + 0.3);
            place(&mut fauna, g, x, LANE_Z, WEST);
            let mut body = animal_mut(&mut fauna, g);
            body.pose.y_m = SURFACE_M;
            body.still_ticks = 0;
            body.speed_m_s = 2.0;
        }
        fauna.step_with(&world, &mut flora, threads);
        casts.push(fan_casts::take());
        ticks.push(Tick {
            animals: fauna.animals().to_vec(),
            steers: [a, b].iter().map(|&id| fauna.steer_of(id)).collect(),
            memories: format!("{:?}", fauna.controllers.memories()),
        });
    }
    FANLESS_OFF.with(|c| c.set(false));
    (ticks, casts, **fauna.ledger, (a, b))
}

fn mode(t: &Tick, id: u64) -> MobilityMode {
    t.animals.iter().find(|x| x.id == id).expect("alive").mobility.mode
}

/// The first tick at or after `from` on which `id` is not perched.
fn took_off(ticks: &[Tick], id: u64, from: usize) -> Option<usize> {
    (from..ticks.len()).find(|&t| mode(&ticks[t], id) != MobilityMode::Perched)
}

#[test]
fn a_perched_bellwing_casts_no_fan_and_does_what_it_did() {
    let (cast, cast_fans, cast_books, (a, b)) = run(1, false);
    let (skipped, skipped_fans, skipped_books, _) = run(1, true);
    // The case is not vacuous: both come down and rest, then each is roused.
    let down = (0..cast.len())
        .find(|&t| mode(&cast[t], a) == MobilityMode::Perched && mode(&cast[t], b) == MobilityMode::Perched)
        .expect("both fed bellwings come down onto the plain");
    assert!(down < HUNGRY_AT as usize, "both perched before B's rest ends (tick {down})");
    assert_eq!(cast[down].steers, vec![Some(Steer::FedRest); 2], "resting fed");
    let b_up = took_off(&cast, b, HUNGRY_AT as usize).expect("B takes off when its rest ends");
    assert!(cast[b_up].steers[1] != Some(Steer::FedRest), "B is no longer resting fed when it rises");
    assert!(b_up < LOOM_FROM as usize, "B rises before the loom starts (tick {b_up})");
    let a_up = took_off(&cast, a, LOOM_FROM as usize).expect("A takes off from the looming body");
    assert_eq!(cast[a_up].steers[0], Some(Steer::Light), "A is turned by the looming shadow (tick {a_up})");
    assert!(mode(&cast[LOOM_FROM as usize - 1], a) == MobilityMode::Perched, "A still rests until the loom");

    // The law: the same world, tick by tick.
    for (t, (x, y)) in cast.iter().zip(&skipped).enumerate() {
        assert_eq!(x, y, "tick {t}: skipping a perched body's fan changed the world");
    }
    assert_eq!(cast_books, skipped_books);

    // The work: while both are perched (and nothing else casts a fan), the cast arm casts
    // two fans every tick, the fanless arm none.
    let both_perched: Vec<usize> = (0..cast.len())
        .filter(|&t| t > 0 && mode(&cast[t - 1], a) == MobilityMode::Perched && mode(&cast[t - 1], b) == MobilityMode::Perched)
        .collect();
    assert!(both_perched.len() > 20, "a real rest: {} ticks", both_perched.len());
    for &t in &both_perched {
        assert_eq!(skipped_fans[t], 0, "tick {t}: a perched bellwing cast its fan");
    }
    // Before: each perched bird casts its fan every tick its last answer was rest (a take-off
    // up, under the fed rest), which is every tick but those it still holds the answer it
    // gave aloft (at most a replan period after it lands).
    let wasted: u64 = both_perched.iter().map(|&t| cast_fans[t]).sum();
    assert!(wasted + 2 * 5 >= 2 * both_perched.len() as u64, "before: two perched bellwings, a fan each nearly every tick ({wasted})");
    let total = |f: &[u64]| f.iter().sum::<u64>();
    eprintln!(
        "BELLWING-T1 fans cast over {TICKS} ticks: {} cast, {} fanless ({} perched ticks for both)",
        total(&cast_fans),
        total(&skipped_fans),
        both_perched.len()
    );
}

#[test]
fn the_fanless_world_is_the_same_at_one_thread_and_four() {
    let (one, ..) = run(1, true);
    let (four, ..) = run(4, true);
    for (t, (x, y)) in one.iter().zip(&four).enumerate() {
        assert_eq!(x, y, "tick {t}");
    }
}
