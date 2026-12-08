//! Animal circadian rhythms. A child of `step`, so a case can reach the controller
//! table. Tiny cases only: a world held at one hour (its tick never advances), one or a
//! few fauna ticks, and a fast day for the one case that has to see the phase change.

use crate::controller::{Actions, Controller, Response};
use crate::{Activity, Command, DT, Fauna, FaunaConfig, Founder, StartingStores, State};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A flat soil plain with the given day clock.
fn plain(day: DayClock) -> World {
    let mut w = World::empty(VoxelConfig {
        width: 12,
        height: 6,
        depth: 6,
        voxel_m: 0.25,
        seed: 5,
        day,
        ..VoxelConfig::default()
    });
    for z in 0..6 {
        for x in 0..12 {
            for y in 1..=2 {
                w.apply(WorldCommand::SetMaterial {
                    x,
                    y,
                    z,
                    material: Material::Soil,
                });
            }
        }
    }
    w
}

fn at_hour(start_hour: f64) -> World {
    plain(DayClock {
        start_hour,
        ..DayClock::default()
    })
}

fn founder(fauna: &mut Fauna, world: &World, which: Founder, reserve: f64) -> usize {
    assert!(fauna.apply(
        world,
        Command::IntroduceFounder {
            x: 4,
            z: 3,
            founder: which,
            stores: StartingStores { body: 1.0, reserve },
            heading_rad: std::f64::consts::FRAC_PI_2,
        }
    ));
    fauna.animals().len() - 1
}

/// What one tick of `fauna` respired, organic matter.
fn respired_by_one_tick(fauna: &mut Fauna, world: &World, flora: &mut Flora) -> f64 {
    let before = fauna.view().ledger.respired_out;
    fauna.step_with(world, flora, 1);
    fauna.view().ledger.respired_out - before
}

fn assert_closes(fauna: &Fauna, when: &str) {
    let v = fauna.view();
    for (held, expected, what) in [
        (v.organic(), v.ledger.expected_organic(), "organic"),
        (v.mineral(), v.ledger.expected_mineral(), "mineral"),
        (v.energy(), v.ledger.expected_energy(), "energy"),
    ] {
        assert!(
            (held - expected).abs() <= 1e-12 * held.abs().max(1e-6),
            "{when}: fauna {what} holds {held}, the ledger expects {expected}"
        );
    }
}

/// A controller that counts how often it is asked and always asks to walk forward.
struct Counting(Arc<AtomicUsize>);

impl Controller for Counting {
    fn drive(&mut self, _observation: &[f64]) -> Response {
        self.0.fetch_add(1, Ordering::Relaxed);
        Response::Bounded(Actions {
            forward: 1.0,
            turn: 0.0,
            feed: 0.0,
        })
    }
    fn reset(&mut self) {}
}

#[test]
fn the_founders_have_their_activity() {
    // RHYTHMS-CADENCE: both lean (`rhythm_tests`); the cases below set the old rhythms.
    let c = FaunaConfig::default();
    assert_eq!(c.founder(Founder::Browser).active, Activity::Leaning);
    assert_eq!(c.founder(Founder::Blind).active, Activity::Leaning);
}

#[test]
fn an_activity_is_awake_in_its_own_phase_and_always_with_the_clock_off() {
    // Diurnal: awake above the day line; nocturnal: below it. The lines are the test's own.
    let life = crate::LifeConfig {
        day_line: 0.3,
        twilight_lo: 0.2,
        twilight_hi: 0.8,
        ..crate::LifeConfig::default()
    };
    assert!(Activity::Diurnal.awake(true, 1.0, &life));
    assert!(!Activity::Diurnal.awake(true, 0.0, &life));
    assert!(!Activity::Diurnal.awake(true, 0.29, &life));
    assert!(Activity::Diurnal.awake(true, 0.31, &life));
    assert!(Activity::Nocturnal.awake(true, 0.0, &life));
    assert!(!Activity::Nocturnal.awake(true, 1.0, &life));
    assert!(Activity::Nocturnal.awake(true, 0.29, &life));
    assert!(!Activity::Nocturnal.awake(true, 0.31, &life));
    // Crepuscular: in the twilight of either end, not in full night or full day.
    assert!(!Activity::Crepuscular.awake(true, 0.0, &life));
    assert!(!Activity::Crepuscular.awake(true, 1.0, &life));
    assert!(Activity::Crepuscular.awake(true, 0.5, &life));
    // Always is always.
    for d in [0.0, 0.5, 1.0] {
        assert!(Activity::Always.awake(true, d, &crate::LifeConfig::default()));
    }
    // The clock off: everyone, whatever the number says.
    for a in [
        Activity::Diurnal,
        Activity::Nocturnal,
        Activity::Crepuscular,
        Activity::Always,
    ] {
        for d in [0.0, 0.5, 1.0] {
            assert!(a.awake(false, d, &crate::LifeConfig::default()), "{a:?} sleeps with the clock off at {d}");
        }
    }
}

/// A diurnal browser at midnight is asleep, and pays half its basal upkeep for it.
#[test]
fn a_diurnal_browser_sleeps_at_midnight_and_pays_half_upkeep() {
    let world = at_hour(0.0);
    assert_eq!(world.life_daylight(), 0.0);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(crate::rhythm::fixed_config());
    let i = founder(&mut fauna, &world, Founder::Browser, 1.0);
    let phys = *fauna.config.founder(Founder::Browser);
    let body = fauna.animals()[i].body;
    let paid = respired_by_one_tick(&mut fauna, &world, &mut flora);
    assert_eq!(fauna.animals()[i].state, State::Asleep);
    let basal = phys.core.maintenance_per_s * body * DT;
    assert!(
        (paid - phys.sleep_upkeep * basal).abs() <= 1e-15,
        "asleep paid {paid}, half of basal is {}",
        0.5 * basal
    );
    assert_closes(&fauna, "asleep");
}

/// **WALL-MATERIALS comfort**: asleep under a shelter's cover `c`, a body pays its sleep upkeep
/// less that share, `sleep_upkeep × (1 − c) × basal`; so a larger cover (timber's) leaves it
/// paying less than a smaller one (stone's), and no cover is the open's sleep upkeep. Awake, the
/// cover changes nothing. Covers 0.3, 0.15, 0.1 and 0 are explicit inputs.
#[test]
fn a_sleepers_cover_cuts_its_sleep_upkeep_by_its_share() {
    let mut paid_by = Vec::new();
    for cover in [0.3, 0.15, 0.1, 0.0] {
        let world = at_hour(0.0);
        let mut flora = Flora::new(FloraConfig::default());
        let mut fauna = Fauna::new(crate::rhythm::fixed_config());
        let i = founder(&mut fauna, &world, Founder::Browser, 1.0);
        let id = fauna.animals()[i].id;
        fauna.body_mut(id).founder_state.sleep_cover = cover;
        let phys = *fauna.config.founder(Founder::Browser);
        let body = fauna.animals()[i].body;
        let paid = respired_by_one_tick(&mut fauna, &world, &mut flora);
        assert_eq!(fauna.animals()[i].state, State::Asleep);
        let want = phys.sleep_upkeep * (1.0 - cover) * phys.core.maintenance_per_s * body * DT;
        assert!((paid - want).abs() <= 1e-15, "cover {cover}: paid {paid}, want {want}");
        assert_closes(&fauna, "covered");
        paid_by.push(paid);
    }
    assert!(paid_by.windows(2).all(|w| w[0] < w[1]), "more cover, less upkeep: {paid_by:?}");
    // Awake at noon the cover is unread.
    let world = at_hour(12.0);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(crate::rhythm::fixed_config());
    let i = founder(&mut fauna, &world, Founder::Browser, 1.0);
    let id = fauna.animals()[i].id;
    fauna.body_mut(id).founder_state.sleep_cover = 0.3;
    let phys = *fauna.config.founder(Founder::Browser);
    let body = fauna.animals()[i].body;
    let paid = respired_by_one_tick(&mut fauna, &world, &mut flora);
    assert_ne!(fauna.animals()[i].state, State::Asleep);
    let basal = phys.core.maintenance_per_s * body * DT;
    assert!(paid >= basal - 1e-15, "awake with a cover it still pays its whole basal: {paid} < {basal}");
}

/// The same browser at noon is awake and pays the whole basal upkeep.
#[test]
fn the_same_browser_is_awake_at_noon_and_pays_full_upkeep() {
    let world = at_hour(12.0);
    assert_eq!(world.life_daylight(), 1.0);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(crate::rhythm::fixed_config());
    let i = founder(&mut fauna, &world, Founder::Browser, 1.0);
    let phys = *fauna.config.founder(Founder::Browser);
    let body = fauna.animals()[i].body;
    let paid = respired_by_one_tick(&mut fauna, &world, &mut flora);
    assert_ne!(fauna.animals()[i].state, State::Asleep);
    let basal = phys.core.maintenance_per_s * body * DT;
    assert!(
        (paid - basal).abs() <= 1e-15,
        "awake paid {paid}, basal {basal}"
    );
}

/// Hunger overrides sleep: a browser with an empty reserve stays awake at midnight; a
/// fed one does not.
#[test]
fn a_starving_browser_stays_awake_at_midnight() {
    let world = at_hour(0.0);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(crate::rhythm::fixed_config());
    let starving = founder(&mut fauna, &world, Founder::Browser, 0.0);
    let fed = founder(&mut fauna, &world, Founder::Browser, 1.0);
    fauna.step_with(&world, &mut flora, 1);
    assert_ne!(fauna.animals()[starving].state, State::Asleep);
    assert_eq!(fauna.animals()[fed].state, State::Asleep);
}

/// A nocturnal shredder is awake at midnight and asleep at noon.
#[test]
fn a_nocturnal_shredder_is_awake_at_midnight_and_asleep_at_noon() {
    for (hour, asleep) in [(0.0, false), (12.0, true)] {
        let world = at_hour(hour);
        let mut flora = Flora::new(FloraConfig::default());
        let mut fauna = Fauna::new(crate::rhythm::fixed_config());
        let i = founder(&mut fauna, &world, Founder::Blind, 1.0);
        fauna.step_with(&world, &mut flora, 1);
        assert_eq!(
            fauna.animals()[i].state == State::Asleep,
            asleep,
            "shredder at hour {hour}"
        );
    }
}

/// With the clock off nothing sleeps, at any lineage's bad hour.
#[test]
fn with_the_clock_off_no_animal_sleeps() {
    let world = plain(DayClock {
        mode: DayMode::Off,
        start_hour: 0.0,
        ..DayClock::default()
    });
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(crate::rhythm::fixed_config());
    let browser = founder(&mut fauna, &world, Founder::Browser, 1.0);
    let shredder = founder(&mut fauna, &world, Founder::Blind, 1.0);
    for _ in 0..5 {
        fauna.step_with(&world, &mut flora, 1);
        assert_ne!(fauna.animals()[browser].state, State::Asleep);
        assert_ne!(fauna.animals()[shredder].state, State::Asleep);
    }
}

/// An asleep animal's controller is not consulted, and it does not move; the same
/// browser awake is consulted and walks.
#[test]
fn an_asleep_animal_is_not_consulted_and_does_not_move() {
    for (hour, asleep) in [(0.0, true), (12.0, false)] {
        let world = at_hour(hour);
        let mut flora = Flora::new(FloraConfig::default());
        let mut fauna = Fauna::new(crate::rhythm::fixed_config());
        let i = founder(&mut fauna, &world, Founder::Browser, 1.0);
        let calls = Arc::new(AtomicUsize::new(0));
        let id = fauna.animals()[i].id;
        fauna.controllers.set(id, Box::new(Counting(calls.clone())));
        let from = fauna.animals()[i].pose;
        let period = Founder::Browser.manifest().cadence_ticks();
        for _ in 0..(3 * period) {
            fauna.step_with(&world, &mut flora, 1);
        }
        let moved = fauna.animals()[i].pose != from;
        if asleep {
            assert_eq!(calls.load(Ordering::Relaxed), 0, "consulted while asleep");
            assert!(!moved, "walked while asleep");
            assert_eq!(fauna.animals()[i].state, State::Asleep);
        } else {
            assert!(calls.load(Ordering::Relaxed) > 0, "never consulted awake");
            assert!(moved, "did not walk awake");
        }
    }
}

/// Through a whole fast day a browser sleeps its night and wakes for its day, and the
/// ledgers stay closed across every change of state.
#[test]
fn a_browser_sleeps_and_wakes_over_a_day_and_the_ledgers_stay_closed() {
    // A 6 s day: 120 ticks. Night is a third of it.
    let mut world = plain(DayClock {
        length_min: 0.1,
        start_hour: 0.0,
        ..DayClock::default()
    });
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(crate::rhythm::fixed_config());
    fauna.config_mut().wild_thirst.on = false; // The sleep cycle spans three days on a waterless plain.
    let i = founder(&mut fauna, &world, Founder::Browser, 1.0);
    let (mut slept, mut woke) = (0u32, 0u32);
    let mut last = State::Resting;
    let mut changes = 0;
    for tick in 0..360 {
        world.step();
        fauna.step_with(&world, &mut flora, 1);
        let s = fauna.animals()[i].state;
        if s == State::Asleep {
            slept += 1;
        } else {
            woke += 1;
        }
        if (s == State::Asleep) != (last == State::Asleep) {
            changes += 1;
        }
        last = s;
        if tick % 30 == 0 {
            assert_closes(&fauna, &format!("tick {tick}"));
        }
    }
    assert!(slept > 60 && woke > 60, "slept {slept}, awake {woke}");
    assert!(
        changes >= 4,
        "only {changes} changes of state in three days"
    );
    assert_closes(&fauna, "end");
}

#[test]
fn both_layers_sleep_without_sampling_and_gliders_sleep_only_perched() {
    struct LayerCounter(Counting, crate::Layer);
    impl Controller for LayerCounter {
        fn drive(&mut self, o: &[f64]) -> Response { self.0.drive(o) }
        fn reset(&mut self) { self.0.reset(); }
        fn layer(&self) -> crate::Layer { self.1 }
    }
    let world = at_hour(0.0);
    for layer in [crate::Layer::Brain, crate::Layer::Heuristic] {
        let mut flora = Flora::new(FloraConfig::default());
        let mut cfg = FaunaConfig::default();
        cfg.founders[Founder::Browser.index()].active = Activity::Diurnal;
        cfg.founders[Founder::Seedporter.index()].active = Activity::Diurnal;
        let mut fauna = Fauna::new(cfg);
        fauna.set_births_enabled(false);
        let calls = Arc::new(AtomicUsize::new(0));
        let i = founder(&mut fauna, &world, Founder::Browser, 1.0);
        let id = fauna.animals()[i].id;
        fauna.body_mut(fauna.animals()[i].id).age_ticks = Founder::Browser.manifest().cadence_ticks() - 1;
        fauna.set_controller(id, Box::new(LayerCounter(Counting(Arc::clone(&calls)), layer)));
        fauna.step_with(&world, &mut flora, 1);
        assert_eq!(fauna.animals()[i].state, State::Asleep, "{layer:?}");
        assert_eq!(calls.load(Ordering::Relaxed), 0, "no sleeping controller is sampled");
        let j = founder(&mut fauna, &world, Founder::Seedporter, 1.0);
        let id = fauna.animals()[j].id;
        fauna.set_controller(id, Box::new(LayerCounter(Counting(Arc::clone(&calls)), layer)));
        for mode in [crate::MobilityMode::Ground, crate::MobilityMode::Perched] {
            fauna.body_mut(fauna.animals()[j].id).mobility.mode = mode;
            fauna.body_mut(fauna.animals()[j].id).state = State::Resting;
            fauna.in_stage(|c, b| super::circadian(c, b, &world.view(), &flora.view(), true, 0.0, 1));
            assert_eq!(fauna.animals()[j].state == State::Asleep, mode == crate::MobilityMode::Perched, "{layer:?} {mode:?}");
        }
    }
}

/// YOUNG-GROWTH: the growth buffer does not sate a young body. Off phase (a diurnal
/// browser at midnight) with its reserve at exactly `growth_reserve_floor` of its cap, a
/// young body (under `birth_body`) is in its hunger emergency and stays up; an adult at the
/// same reserve fraction sleeps, and so does the young when the floor is zero (the buffer
/// it holds is then ordinary reserve). Explicit knobs: the fixture's own numbers.
#[test]
fn a_young_at_its_growth_buffer_stays_up_off_phase_and_an_adult_sleeps() {
    let world = at_hour(0.0);
    for (floor, young, awake) in [(0.5, true, true), (0.5, false, false), (0.0, true, false)] {
        let flora = Flora::new(FloraConfig::default());
        let mut cfg = FaunaConfig::default();
        let p = &mut cfg.founders[Founder::Browser.index()];
        p.active = Activity::Diurnal;
        p.core.reserve_cap = 0.5;
        p.core.birth_body = p.core.body_max;
        p.core.body_min = 0.1 * p.core.body_max;
        p.core.growth_reserve_floor = floor;
        let body = if young { 0.5 * p.core.body_max } else { p.core.body_max };
        let reserve = 0.5 * p.core.reserve_cap * body;
        let mut fauna = Fauna::new(cfg);
        fauna.set_births_enabled(false);
        let i = founder(&mut fauna, &world, Founder::Browser, 0.5);
        let id = fauna.animals()[i].id;
        {
            let mut a = fauna.body_mut(id);
            a.body = body;
            a.reserve = reserve;
            a.reproduction.brood = 0.0;
            a.emergency = false;
            a.state = State::Resting;
        }
        fauna.in_stage(|c, b| super::circadian(c, b, &world.view(), &flora.view(), true, 0.0, 1));
        let a = &fauna.animals()[i];
        assert_eq!(a.state != State::Asleep, awake, "floor {floor} young {young}: state {:?}", a.state);
        assert_eq!(a.emergency, awake, "floor {floor} young {young}");
    }
}

#[path = "young_growth_independent_tests.rs"]
mod young_growth_independent;
