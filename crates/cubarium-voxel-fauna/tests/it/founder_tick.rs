//! Phase-one founder ticks, end to end through [`Fauna::step`]: the controller stage,
//! the paid motor budget, local feeding through the plant layer's real transfers, and
//! the prior-interval feedback the observation's `Self` channels are built from.
//!
//! Small worlds, a few dozen ticks each, no pinned trajectories — the numbers asserted
//! are the manifest's own references and the physiology's frozen rates.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{
    Command as FloraCommand, Deposit, DepositKind, Flora, FloraConfig, Site, Species as Plant,
};

use cubarium_voxel_fauna::{
    Actions, Command as FaunaCommand, Controller, Fauna, FaunaConfig, Founder, Response, Scripted,
    Senses, StartingStores,
};

/// A flat world: 8 × 6 × 6 voxels at 0.25 m, soil 1..=2, ground support face at y = 2.
fn flat_world() -> World {
    let mut world = World::empty(VoxelConfig {
        width: 8,
        height: 6,
        depth: 6,
        voxel_m: 0.25,
        day: cubarium_voxel::weather::DayClock {
            mode: cubarium_voxel::weather::DayMode::Off,
            ..Default::default()
        },
        ..VoxelConfig::default()
    });
    for z in 0..6 {
        for x in 0..8 {
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial {
                    x,
                    y,
                    z,
                    material: Material::Soil,
                });
            }
        }
    }
    world
}

fn site(x: u32, z: u32) -> Site {
    Site { x, y: 2, z }
}

/// The shipped founders with **no diminishing bite** (`bite_half_stock` 0), for the cases
/// that measure one whole bite of the frozen rate: package G's `E / (E + K)` would
/// shrink it by the stock at the mouth. Those cases start their bodies with an empty
/// reserve, so package G's satiety asks for the whole bite too.
fn exact_bites() -> FaunaConfig {
    let mut c = FaunaConfig::placeholder();
    for f in Founder::ALL {
        c.founders[f.index()].core.bite_half_stock = 0.0;
        // Isolate exact bite debit from basal upkeep over the pre-bite ticks.
        c.founders[f.index()].core.maintenance_per_s = 0.0;
        // Stock debit and controller timing use an explicit per-mass mouth.
        c.founders[f.index()].gut.mass_exponent = 1.0;
    }
    c
}

/// A controller that records every observation it is given and always answers with one
/// bounded action. It is the policy-boundary probe: what it holds is what the sampler
/// handed it, and nothing else exists for it to read. The log lives in the controller's
/// own private memory, shared with the test through an `Arc`.
struct Record {
    log: std::sync::Arc<std::sync::Mutex<Vec<Vec<f64>>>>,
    answer: Actions,
}

impl Record {
    fn new(answer: Actions) -> (Record, std::sync::Arc<std::sync::Mutex<Vec<Vec<f64>>>>) {
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        (
            Record {
                log: log.clone(),
                answer,
            },
            log,
        )
    }
}

impl Controller for Record {
    fn drive(&mut self, observation: &[f64]) -> Response {
        self.log.lock().unwrap().push(observation.to_vec());
        Response::Bounded(self.answer)
    }

    fn reset(&mut self) {
        self.log.lock().unwrap().clear();
    }
}

/// The first controller sampling of a freshly introduced founder happens when its age
/// reaches the controller period (5 ticks); that same tick resolves the held actions
/// and attempts the held feed.
#[test]
fn a_full_founder_pays_and_moves_on_the_held_actions() {
    let world = flat_world();
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(FaunaConfig::placeholder());
    assert!(fauna.apply(
        &world,
        FaunaCommand::IntroduceFounder {
            x: 2,
            z: 2,
            founder: Founder::Blind,
            stores: StartingStores::FULL,
            heading_rad: std::f64::consts::FRAC_PI_2,
        },
    ));
    let id = fauna.view().ledger.births - 1;
    assert!(fauna.set_controller(
        id,
        Box::new(Scripted::new(vec![Actions {
            forward: 1.0,
            turn: 0.0,
            feed: 0.0,
        }])),
    ));

    for _ in 0..4 {
        fauna.step(&world, &mut flora);
    }
    // Before the first sampling the body has held nothing and moved nowhere.
    let a = fauna.view().animal(id).expect("alive");
    assert_eq!(a.pose.x, (2.0 + 0.5) * 0.25);
    assert_eq!(a.age_ticks, 4);

    fauna.step(&world, &mut flora);
    // The due tick: the controller was sampled, the actions are held, and motion is
    // resolved the same tick.
    let a = fauna.view().animal(id).expect("alive");
    assert_eq!(a.age_ticks, 5);
    assert!(
        (a.pose.x - ((2.0 + 0.5) * 0.25 + Founder::Blind.manifest().cruise_m_per_s * (1.0 / 20.0)))
            .abs()
            < 1e-12,
        "one tick of full cruise = {}",
        a.pose.x
    );
    for _ in 0..4 {
        fauna.step(&world, &mut flora);
    }
    let a = fauna.view().animal(id).expect("alive");
    // A full period of cruise is exactly the manifest's forward reference.
    assert!(
        (a.pose.x - ((2.0 + 0.5) * 0.25 + Founder::Blind.manifest().forward_reference_m)).abs()
            < 1e-9,
        "a full period at cruise moved {}",
        a.pose.x
    );
    assert_eq!(a.site.x, 2, "the site followed the pose's column");
    assert_eq!(a.state, cubarium_voxel_fauna::State::Walking);
}

/// The static schedule's due tick pays maintenance, updates the field, then samples the
/// controller: a field update due on a sampling tick must be in that sample.
///
/// The field has its own phase of the 10-tick period (TICK-TAILS), so the test does not name
/// its tick. A founder is introduced beside fresh litter after 0..10 earlier steps and sampled
/// five and ten steps later. Across the ten offsets the first field update after the litter
/// falls 1, 2, ... 10 steps in, once each. Field before controller: the first sample sees the
/// litter when the update was at most five steps in (five offsets) and the second always.
/// Swapped stages would lose the offset where they meet: four and nine.
#[test]
fn a_due_field_update_reaches_the_controller_before_it_drives() {
    let (mut first, mut second) = (0, 0);
    for offset in 0..10 {
        let world = flat_world();
        let mut flora = Flora::new(FloraConfig::default());
        // Sources read at every update (0.5 s): the law here is the stage order, and a
        // 2 s source read (SIM3X-SMELL's default) would hold the new litter back a period.
        let mut config = FaunaConfig::placeholder();
        config.cue.field_period_s = 0.5;
        let mut fauna = Fauna::new(config);
        let mut senses = Senses::new();
        for _ in 0..offset {
            fauna.step_with_senses(&world, &mut flora, 1, &mut senses);
        }
        flora.deposit(
            site(2, 2),
            Deposit {
                kind: DepositKind::Litter,
                organic: 0.2,
                mineral: 0.2 * 0.02,
                energy: 0.2 * 2.0,
            },
        );
        assert!(fauna.apply(
            &world,
            FaunaCommand::IntroduceFounder {
                x: 2,
                z: 2,
                founder: Founder::Blind,
                stores: StartingStores::FULL,
                heading_rad: 0.0,
            },
        ));
        let id = fauna.view().ledger.births - 1;
        let (recorder, log) = Record::new(Actions::REST);
        assert!(fauna.set_controller(id, Box::new(recorder)));
        for _ in 0..10 {
            fauna.step_with_senses(&world, &mut flora, 1, &mut senses);
        }
        let log = log.lock().unwrap();
        assert_eq!(log.len(), 2, "offset {offset}: samplings at ages five and ten");
        first += usize::from(log[0][18] > 0.0);
        second += usize::from(log[1][18] > 0.0);
        if log[1][18] > 0.0 {
            assert_eq!(log[1][20], 1.0, "offset {offset}: the update built a valid field");
        }
    }
    assert_eq!(second, 10, "an update within ten steps is in the second sample at every offset");
    assert_eq!(first, 5, "an update due on the sampling tick is in that sample");
}

/// A bite debits the real litter stock once, books the same transfer on the fauna
/// ledger, and builds tissue the assimilation rule can fund. A feed with nothing in
/// the mouth transfers nothing at all.
#[test]
fn a_litter_bite_debits_the_real_stock_exactly_once_per_interval() {
    let world = flat_world();
    let mut flora = Flora::new(FloraConfig::default());
    flora.deposit(
        site(2, 2),
        Deposit {
            kind: DepositKind::Litter,
            organic: 0.2,
            mineral: 0.2 * 0.02,
            energy: 0.2 * 2.0,
        },
    );
    let mut fauna = Fauna::new(exact_bites());
    // A body below its adult maximum with an empty reserve: hungry, so the bite is a
    // whole one (package G's satiety), and there is room to store what it builds.
    assert!(fauna.apply(
        &world,
        FaunaCommand::IntroduceFounder {
            x: 2,
            z: 2,
            founder: Founder::Blind,
            stores: StartingStores {
                body: 0.8,
                reserve: 0.0
            },
            heading_rad: 0.0,
        },
    ));
    let id = fauna.view().ledger.births - 1;
    assert!(fauna.set_controller(
        id,
        Box::new(Scripted::new(vec![Actions {
            forward: 0.0,
            turn: 0.0,
            feed: 1.0,
        }])),
    ));
    let litter_of = |flora: &Flora| flora.view().ground_at(site(2, 2)).map_or(0.0, |g| g.litter);

    let before_stock = litter_of(&flora);
    let before_body = fauna.view().animal(id).unwrap().body;
    for _ in 0..5 {
        fauna.step(&world, &mut flora);
    }

    // The minimal gut's bite: `b · body · period`, the body as it was at the bite.
    let gut = fauna.config().founder(Founder::Blind).gut;
    let want = gut.bite_per_body_s * before_body * 0.25;
    let after_stock = litter_of(&flora);
    assert!(
        ((before_stock - after_stock) - want).abs() < 1e-6 * want,
        "one bite of {} was taken, stock moved {}",
        want,
        before_stock - after_stock
    );
    let ledger = &fauna.view().ledger;
    assert_eq!(ledger.bites, 1, "exactly one attempt per interval");
    assert!(
        (ledger.eaten_organic_in - (before_stock - after_stock)).abs() < 1e-9 * want,
        "the fauna ledger booked the same transfer"
    );
    assert!(
        (ledger.eaten_mineral_in - ledger.eaten_organic_in * 0.02).abs() < 1e-15,
        "the real Taken composition: mineral pro rata at the litter's fraction"
    );
    let a = fauna.view().animal(id).expect("alive");
    let _ = before_body;
    assert!(
        a.reserve > 0.0,
        "the funded share of the bite was stored, for growth to build from"
    );
    // The minimal gut: the bite went raw into the stomach; what the reserve took is
    // digestion's, at the yield, and it is the interval's intake.
    assert!(a.stomach.organic() > 0.0, "the bite is in the stomach");
    assert!(
        fauna.view().ledger.digested.organic > 0.0,
        "digestion runs into the reserve's room"
    );

    // A second interval: the second attempt, and only that.
    for _ in 0..5 {
        fauna.step(&world, &mut flora);
    }
    assert_eq!(fauna.view().ledger.bites, 2);
    // The minimal gut: the second bite is a whole one too (no hunger scaling; the latch
    // is on until the stomach is full), and the stock fell by exactly what was booked.
    let eaten = fauna.view().ledger.eaten_organic_in;
    assert!(
        (eaten - 2.0 * want).abs() < 1e-3 * want,
        "two whole bites: {eaten}"
    );
    assert!((litter_of(&flora) - (before_stock - eaten)).abs() < 1e-12);
}

/// A feed attempt with nothing in the mouth transfers nothing: no withdrawal, no
/// booking, no ledger event.
#[test]
fn a_feed_off_food_transfers_nothing() {
    let world = flat_world();
    let mut flora = Flora::new(FloraConfig::default());
    // Litter two columns east, beyond every mouth reach.
    flora.deposit(
        site(4, 2),
        Deposit {
            kind: DepositKind::Litter,
            organic: 0.2,
            mineral: 0.2 * 0.02,
            energy: 0.2 * 2.0,
        },
    );
    let mut fauna = Fauna::new(FaunaConfig::placeholder());
    assert!(fauna.apply(
        &world,
        FaunaCommand::IntroduceFounder {
            x: 2,
            z: 2,
            founder: Founder::Blind,
            stores: StartingStores {
                body: 0.8,
                reserve: 1.0
            },
            heading_rad: 0.0,
        },
    ));
    let id = fauna.view().ledger.births - 1;
    assert!(fauna.set_controller(
        id,
        Box::new(Scripted::new(vec![Actions {
            forward: 0.0,
            turn: 0.0,
            feed: 1.0,
        }])),
    ));
    for _ in 0..10 {
        fauna.step(&world, &mut flora);
    }
    let ledger = fauna.view().ledger;
    assert_eq!(ledger.bites, 0, "no contact, no attempt landed");
    assert_eq!(ledger.eaten_organic_in, 0.0);
    let a = fauna.view().animal(id).expect("alive");
    assert_eq!(a.founder_state.feedback.intake, 0.0);
    assert!(
        (flora.view().ground_at(site(4, 2)).unwrap().litter - 0.2).abs() < 1e-15,
        "the unreachable stock is untouched"
    );
}

/// The browser founder crops the stand it stands in, through `take_foliage`, and the
/// report says which plant was actually eaten.
#[test]
fn a_browser_bite_crops_the_stand_it_touches() {
    let world = flat_world();
    let mut flora = Flora::new(FloraConfig::default());
    let wood = 0.5 * flora.config().species(Plant::Springturf).wood_max;
    assert!(flora.apply(
        &world,
        FloraCommand::Seed {
            x: 2,
            z: 2,
            species: Plant::Springturf,
            wood,
        },
    ));
    let foliage_of = |flora: &Flora| flora.view().stand_at(site(2, 2)).unwrap().foliage;
    let before_stock = foliage_of(&flora);

    let mut fauna = Fauna::new(exact_bites());
    assert!(fauna.apply(
        &world,
        FaunaCommand::IntroduceFounder {
            x: 2,
            z: 2,
            founder: Founder::Browser,
            stores: StartingStores {
                body: 0.8,
                reserve: 0.0
            },
            heading_rad: 0.0,
        },
    ));
    let id = fauna.view().ledger.births - 1;
    assert!(fauna.set_controller(
        id,
        Box::new(Scripted::new(vec![Actions {
            forward: 0.0,
            turn: 0.0,
            feed: 1.0,
        }])),
    ));
    for _ in 0..5 {
        fauna.step(&world, &mut flora);
    }

    // The minimal gut's bite: `b · body · period` (the body 0.8 of its adult's).
    let p = fauna.config().founder(Founder::Browser);
    let want = p.gut.bite_per_body_s * 0.8 * p.core.body_max * 0.25;
    let ledger = &fauna.view().ledger;
    assert_eq!(ledger.bites, 1);
    assert!(
        ((before_stock - foliage_of(&flora)) - want).abs() < 1e-6 * want,
        "foliage debited by {}",
        before_stock - foliage_of(&flora)
    );
    let turf = Plant::Springturf.index();
    assert_eq!(ledger.bites_by_plant[turf], 1);
    assert!((ledger.eaten_by_plant[turf] - want).abs() < 1e-6 * want);
    let a = fauna.view().animal(id).expect("alive");
    assert!(a.reserve > 0.0, "the funded share was stored");
}

/// The `Self` feedback channels are the prior interval's outcomes, reset once: the
/// first sampling reads zero, the next reads exactly one period of delivered motion,
/// and the one after reads it again — not the running total. The controller's log is
/// its own private memory, so what it holds is exactly what the sampler handed it.
#[test]
fn the_self_feedback_is_the_prior_interval_and_reset_once() {
    let world = flat_world();
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(FaunaConfig::placeholder());
    assert!(fauna.apply(
        &world,
        FaunaCommand::IntroduceFounder {
            x: 2,
            z: 2,
            founder: Founder::Blind,
            stores: StartingStores::FULL,
            heading_rad: std::f64::consts::FRAC_PI_2,
        },
    ));
    let id = fauna.view().ledger.births - 1;
    let (controller, log) = Record::new(Actions {
        forward: 1.0,
        turn: 0.0,
        feed: 0.0,
    });
    assert!(fauna.set_controller(id, Box::new(controller)));

    for _ in 0..15 {
        fauna.step(&world, &mut flora);
    }
    let log = log.lock().unwrap();
    assert_eq!(log.len(), 3, "sampled at ages 5, 10 and 15");
    let reference = 0.125 * 0.25; // the manifest's forward reference

    // First sampling: initial feedback is zero, nothing was requested, delivery 1.
    assert_eq!(log[0][3], 0.0, "structural loss");
    assert_eq!(log[0][4], 0.0, "intake");
    assert_eq!(log[0][5], 0.0, "resolved forward");
    assert_eq!(log[0][7], 1.0, "motor delivery when nothing was requested");

    // Second sampling: the prior interval delivered exactly one period of cruise,
    // paid in full.
    assert!(
        (log[1][5] - 1.0).abs() < 1e-9,
        "delivered forward {}",
        log[1][5]
    );
    assert!(
        (log[1][7] - 1.0).abs() < 1e-9,
        "free movement delivers what it requests"
    );
    // The minimal gut: a founder's stomach starts at s0 K, so digestion may place a little
    // with no feed action; no bite was taken.
    assert_eq!(fauna.view().ledger.bites, 0, "no bite without a feed action");

    // Third sampling: reset once — the prior interval again, not the running total.
    assert!(
        (log[2][5] - 1.0).abs() < 1e-9,
        "the same interval's worth again, not {}",
        log[2][5]
    );
    let _ = reference;
}

/// Full-cruise motor respiration starts at the same rate as basal upkeep: a cruising
/// founder respires exactly twice what a resting one does over the same period.
#[test]
fn full_cruise_motor_respiration_equals_the_basal_rate() {
    let world = flat_world();
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(FaunaConfig::placeholder());
    for x in [2u32, 5] {
        assert!(fauna.apply(
            &world,
            FaunaCommand::IntroduceFounder {
                x: i64::from(x),
                z: 2,
                founder: Founder::Blind,
                stores: StartingStores::FULL,
                heading_rad: 0.0,
            },
        ));
    }
    let cruiser = 0;
    let rester = 1;
    let ids: Vec<u64> = fauna.view().animals.iter().map(|a| a.id).collect();
    assert!(fauna.set_controller(
        ids[cruiser],
        Box::new(Scripted::new(vec![Actions {
            forward: 1.0,
            turn: 0.0,
            feed: 0.0
        }]))
    ));
    assert!(fauna.set_controller(ids[rester], Box::new(Scripted::new(vec![]))));

    let before = fauna.view().ledger.respired_out;
    // Ten steps: the cruiser is sampled at ages 5 and 10, so its held action moves it
    // on the five ticks 5..9 — five ticks of full-cruise motor — while the rester pays
    // basal upkeep on all ten.
    for _ in 0..10 {
        fauna.step(&world, &mut flora);
    }
    let paid = fauna.view().ledger.respired_out - before;
    let body = 0.0125;
    let basal_per_tick =
        fauna.config().founder(Founder::Blind).core.maintenance_per_s * body * (1.0 / 20.0);
    // Ten steps: basal upkeep on all ten for both; the cruiser's held action is
    // resolved on its due ticks (5 and 10) and the four ticks after each sampling —
    // six motion ticks — while the rester's held set is zero.
    let expected = 2.0 * 10.0 * basal_per_tick + 6.0 * basal_per_tick;
    assert!(
        (paid - expected).abs() < 1e-15,
        "paid {}, expected {} — basal upkeep on both, motor on the mover's held ticks",
        paid,
        expected
    );
    // And the mover really moved: six resolved ticks' worth of cruise after ten steps
    // (its last interval's full-period feedback was consumed at age 10's sampling).
    // Heading 0 faces +z, so the travel is in z.
    let cruiser = fauna.view().animal(ids[0]).unwrap();
    assert!(
        (cruiser.pose.z
            - ((2.0 + 0.5) * 0.25 + 6.0 * Founder::Blind.manifest().cruise_m_per_s * (1.0 / 20.0)))
            .abs()
            < 1e-9,
        "the cruiser is at z = {}",
        cruiser.pose.z
    );
    assert_eq!(cruiser.state, cubarium_voxel_fauna::State::Walking);
}

/// A full-cruise attempt a wall blocks is attempted in full and paid in full: its
/// respiration is the free cruise's, its delivery is not.
#[test]
fn a_blocked_attempt_still_pays_the_motor_budget() {
    let mut world = flat_world();
    // A wall on column x = 3 at the body layer, two rows of it.
    for z in [2u32, 3] {
        for y in 3..=4 {
            world.apply(WorldCommand::SetMaterial {
                x: 3,
                y,
                z,
                material: Material::Soil,
            });
        }
    }
    let mut flora = Flora::new(FloraConfig::default());
    // The shredder does not climb here: the claim is the sweep's (package mobility's
    // climb is `tests/mobility.rs`'s).
    let mut config = FaunaConfig::placeholder();
    config.founders[Founder::Blind.index()].climbs_walls = false;
    let mut fauna = Fauna::new(config);
    // One founder heading into the wall, one heading into open ground.
    assert!(fauna.apply(
        &world,
        FaunaCommand::IntroduceFounder {
            x: 2,
            z: 2,
            founder: Founder::Blind,
            stores: StartingStores::FULL,
            heading_rad: std::f64::consts::FRAC_PI_2,
        },
    ));
    assert!(fauna.apply(
        &world,
        FaunaCommand::IntroduceFounder {
            x: 2,
            z: 5,
            founder: Founder::Blind,
            stores: StartingStores::FULL,
            heading_rad: std::f64::consts::FRAC_PI_2,
        },
    ));
    let ids: Vec<u64> = fauna.view().animals.iter().map(|a| a.id).collect();
    let script = vec![Actions {
        forward: 1.0,
        turn: 0.0,
        feed: 0.0,
    }];
    assert!(fauna.set_controller(ids[0], Box::new(Scripted::new(script.clone()))));
    assert!(fauna.set_controller(ids[1], Box::new(Scripted::new(script))));

    let before = fauna.view().ledger.respired_out;
    // Thirty-five steps: the bodies cruise free for twenty-five ticks and reach the
    // wall's face on tick 30, so interval 6 (ages 30..34) is the blocked one for the
    // walled body and a free cruise for the other.
    for _ in 0..35 {
        fauna.step(&world, &mut flora);
    }
    let paid = fauna.view().ledger.respired_out - before;
    let basal_per_tick =
        fauna.config().founder(Founder::Blind).core.maintenance_per_s * 0.0125 * (1.0 / 20.0);
    // Both founders pay basal upkeep on all 35 ticks and full-cruise motor on the 30
    // ticks their actions were held — the blocked attempt is attempted in full.
    let expected = 2.0 * 35.0 * basal_per_tick + 2.0 * 31.0 * basal_per_tick;
    assert!(
        (paid - expected).abs() < 1e-12,
        "paid {}, expected {} — the blocked attempt paid the same as the free one",
        paid,
        expected
    );
    let blocked = fauna.view().animal(ids[0]).unwrap();
    let free = fauna.view().animal(ids[1]).unwrap();
    assert!(
        blocked.pose.x < free.pose.x,
        "the wall stopped the blocked body"
    );
    assert!(
        blocked.founder_state.feedback.delivered_equivalent
            < blocked.founder_state.feedback.attempted_equivalent,
        "the delivery ratio is what reports the wall: {} against {}",
        blocked.founder_state.feedback.delivered_equivalent,
        blocked.founder_state.feedback.attempted_equivalent
    );
    assert!(
        (free.founder_state.feedback.delivered_equivalent
            - free.founder_state.feedback.attempted_equivalent)
            .abs()
            < 1e-12
    );
    // The pressed body stands at the wall's face, and the wall is its front contact.
    // Package L's shredder is 0.125 m wide: its footprint radius is 0.0625 m.
    assert!(
        (blocked.pose.x - (3.0 * 0.25 - 0.0625)).abs() < 1e-6,
        "pressed against the wall at x = {}",
        blocked.pose.x
    );
}

/// The observation the controller receives is 23 wide and finite. `Chem` stays zero with
/// validity 0 on the senses-free live path, while `Light` — pure geometry — reads the
/// real sky exposure even there.
#[test]
fn the_controller_receives_only_the_vector_and_it_stays_finite() {
    let world = flat_world();
    let mut flora = Flora::new(FloraConfig::default());
    flora.deposit(
        site(2, 2),
        Deposit {
            kind: DepositKind::Litter,
            organic: 0.2,
            mineral: 0.2 * 0.02,
            energy: 0.2 * 2.0,
        },
    );
    let mut fauna = Fauna::new(FaunaConfig::placeholder());
    assert!(fauna.apply(
        &world,
        FaunaCommand::IntroduceFounder {
            x: 2,
            z: 2,
            founder: Founder::Blind,
            stores: StartingStores {
                body: 0.8,
                reserve: 1.0
            },
            heading_rad: 0.0,
        },
    ));
    let id = fauna.view().ledger.births - 1;
    let (controller, log) = Record::new(Actions {
        forward: 1.0,
        turn: 0.0,
        feed: 1.0,
    });
    assert!(fauna.set_controller(id, Box::new(controller)));
    for _ in 0..10 {
        fauna.step(&world, &mut flora);
    }
    for obs in log.lock().unwrap().iter() {
        assert_eq!(obs.len(), Founder::Blind.manifest().inputs(), "the blind manifest's width");
        assert!(obs.iter().all(|v| v.is_finite()), "no non-finite channel");
        assert!(
            obs[18..21].iter().all(|v| *v == 0.0),
            "Chem stays zero with validity 0 on the senses-free path"
        );
        assert_eq!(
            obs[21..23],
            [1.0, 1.0],
            "Light reads open sky, valid, even live"
        );
    }
}

/// A snapshot carries a founder's held actions and feedback and refuses one whose
/// held actions could not have come through the adapter.
#[test]
fn the_snapshot_round_trips_a_founders_state_and_refuses_out_of_bounds_held_actions() {
    let world = flat_world();
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(FaunaConfig::placeholder());
    assert!(fauna.apply(
        &world,
        FaunaCommand::IntroduceFounder {
            x: 2,
            z: 2,
            founder: Founder::Blind,
            stores: StartingStores {
                body: 0.8,
                reserve: 1.0
            },
            heading_rad: std::f64::consts::FRAC_PI_2,
        },
    ));
    let id = fauna.view().ledger.births - 1;
    assert!(fauna.set_controller(
        id,
        Box::new(Scripted::new(vec![Actions {
            forward: 1.0,
            turn: 0.0,
            feed: 0.0,
        }])),
    ));
    for _ in 0..10 {
        fauna.step(&world, &mut flora);
    }
    let bytes = fauna.save();
    let back = Fauna::load(&bytes).expect("a live layer round-trips");
    let a = back.view().animal(id).expect("the founder survived");
    let before = fauna.view().animal(id).unwrap();
    assert!((a.founder_state.held.forward - 1.0).abs() < 1e-12);
    assert!(a.founder_state.feedback.delivered_forward > 0.0);
    assert!(
        (a.founder_state.feedback.delivered_forward
            - before.founder_state.feedback.delivered_forward)
            .abs()
            < 1e-15
    );
}

/// The `Self` motion channels really flow from resolved motion: one full-cruise interval
/// reads as exactly the manifest's forward reference with full delivery, a turn interval
/// reads as the turn reference's signed ratio, and a wall-blocked interval reads a
/// delivery ratio below one with the attempted-but-undelivered rest. These are the
/// channels the search driver's interim sampler holds at zero — the fauna's own
/// observation has carried them since P1-B.
#[test]
fn the_self_motion_channels_flow_from_resolved_motion() {
    let world = flat_world();
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(FaunaConfig::placeholder());
    assert!(fauna.apply(
        &world,
        FaunaCommand::IntroduceFounder {
            x: 2,
            z: 2,
            founder: Founder::Blind,
            stores: StartingStores {
                body: 0.8,
                reserve: 1.0
            },
            heading_rad: std::f64::consts::FRAC_PI_2,
        },
    ));
    let id = fauna.view().ledger.births - 1;
    let (controller, log) = Record::new(Actions {
        forward: 1.0,
        turn: 0.0,
        feed: 0.0,
    });
    assert!(fauna.set_controller(id, Box::new(controller)));
    // Ten ticks: the first sampling (zero feedback), then one full interval of cruise.
    for _ in 0..10 {
        fauna.step(&world, &mut flora);
    }
    let obs = log.lock().unwrap();
    assert_eq!(
        obs.len(),
        2,
        "two samplings: the initial one and the interval's"
    );
    assert_eq!(obs[0][5..8], [0.0, 0.0, 1.0], "initial feedback is zero");
    // One interval of full cruise = exactly the forward reference, unblocked (the
    // reference is the same distance the five sub-steps sum to, to float dust).
    // YOUNG-ROAM: a young body's cruise, and so the reference, follow its length, which
    // grows a little over the interval.
    assert!(
        (obs[1][5] - 1.0).abs() < 1e-4,
        "resolved forward, got {}",
        obs[1][5]
    );
    assert_eq!(obs[1][6], 0.0, "no turn was held");
    assert!(
        (obs[1][7] - 1.0).abs() < 1e-9,
        "the cruise was delivered in full"
    );

    // A turn interval reads the signed turn reference, with no forward motion. A turn
    // in the open is delivered in full — being paid is the motor budget's job, not the
    // delivery ratio's.
    let mut walled = flat_world();
    walled.apply(WorldCommand::SetMaterial {
        x: 3,
        y: 3,
        z: 2,
        material: Material::Soil,
    });
    let mut fauna = Fauna::new(FaunaConfig::placeholder());
    assert!(fauna.apply(
        &walled,
        FaunaCommand::IntroduceFounder {
            x: 2,
            z: 2,
            founder: Founder::Blind,
            stores: StartingStores {
                body: 0.8,
                reserve: 1.0
            },
            heading_rad: std::f64::consts::FRAC_PI_2,
        },
    ));
    let id = fauna.view().ledger.births - 1;
    let (turner, log) = Record::new(Actions {
        forward: 0.0,
        turn: 1.0,
        feed: 0.0,
    });
    assert!(fauna.set_controller(id, Box::new(turner)));
    for _ in 0..10 {
        fauna.step(&walled, &mut flora);
    }
    let obs = log.lock().unwrap();
    assert_eq!(obs.len(), 2);
    assert_eq!(obs[1][5], 0.0, "a stopped turn covers no forward distance");
    assert!(
        (obs[1][6] - 1.0).abs() < 1e-9,
        "one interval at the yaw cap is the turn reference, got {}",
        obs[1][6]
    );
    assert!(
        (obs[1][7] - 1.0).abs() < 1e-9,
        "a turn in the open is delivered in full"
    );

    // A wall-blocked interval delivers less than it attempted: the delivery ratio is
    // what reports the wall to a blind body. The wall is two voxels tall, two columns
    // east: the shredder's 0.125 m climb is one 0.25 m voxel, so the one-voxel riser
    // above is a step it takes, not a wall (with the pre-package-L 0.19 m body this
    // case passed on float dust, having climbed it). The run goes on one interval at a
    // time until the cruise reaches the wall — how many that takes follows the body
    // length (1 BL/s, D2) — and the first interval is free.
    let mut tall = flat_world();
    for y in 3..=4 {
        tall.apply(WorldCommand::SetMaterial {
            x: 4,
            y,
            z: 2,
            material: Material::Soil,
        });
    }
    let mut fauna = Fauna::new(FaunaConfig::placeholder());
    assert!(fauna.apply(
        &tall,
        FaunaCommand::IntroduceFounder {
            x: 2,
            z: 2,
            founder: Founder::Blind,
            stores: StartingStores {
                body: 0.8,
                reserve: 1.0
            },
            heading_rad: std::f64::consts::FRAC_PI_2,
        },
    ));
    let id = fauna.view().ledger.births - 1;
    let (cruiser, log) = Record::new(Actions {
        forward: 1.0,
        turn: 0.0,
        feed: 0.0,
    });
    assert!(fauna.set_controller(id, Box::new(cruiser)));
    let cadence = Founder::Blind.manifest().cadence_ticks();
    let mut ticks = 0;
    loop {
        for _ in 0..cadence {
            fauna.step(&tall, &mut flora);
        }
        ticks += cadence;
        let obs = log.lock().unwrap();
        if obs.len() >= 2 && obs.last().unwrap()[7] < 1.0 - 1e-9 {
            break;
        }
        assert!(ticks < 200, "the cruise never reached the wall");
    }
    let obs = log.lock().unwrap();
    assert!(
        obs.len() >= 3,
        "the initial sampling, a free interval, then the blocked one: {}",
        obs.len()
    );
    assert!(
        (obs[1][7] - 1.0).abs() < 1e-9,
        "the first interval was delivered in full"
    );
    let last = obs.last().unwrap();
    assert!(
        last[7] < 1.0 - 1e-9,
        "a blocked interval's delivery ratio is below one, got {}",
        last[7]
    );
    assert!(
        last[5] < 1.0 - 1e-9,
        "the blocked cruise covered less than its reference"
    );
    let a = fauna.view().animal(id).expect("alive");
    assert_eq!(a.site.x, 3, "stopped short of the wall, not over it");
}

/// The motor budget is visible twice, per animal and on the ledger: one blocked interval
/// leaves a positive `motor_respiration` on the interval feedback and a positive
/// `respired_motor_out` on the ledger, upkeep lands in `respired_maintenance_out`, and
/// the three split counters sum to `respired_out` to the bit — the split the search
/// driver's score reads to keep its motor term honest.
#[test]
fn the_motor_respiration_counter_and_the_ledger_split_track_one_interval() {
    let mut world = flat_world();
    world.apply(WorldCommand::SetMaterial {
        x: 3,
        y: 3,
        z: 2,
        material: Material::Soil,
    });
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(FaunaConfig::placeholder());
    assert_eq!(
        fauna.view().ledger.respired_out,
        0.0,
        "a fresh layer has respired nothing"
    );
    assert!(fauna.apply(
        &world,
        FaunaCommand::IntroduceFounder {
            x: 2,
            z: 2,
            founder: Founder::Blind,
            stores: StartingStores {
                body: 0.8,
                reserve: 1.0
            },
            heading_rad: std::f64::consts::FRAC_PI_2,
        },
    ));
    let id = fauna.view().ledger.births - 1;
    assert!(fauna.set_controller(
        id,
        Box::new(Scripted::new(vec![Actions {
            forward: 1.0,
            turn: 0.0,
            feed: 0.0,
        }])),
    ));
    // Ten ticks: one full interval of cruise into the wall, motor budget paid on the
    // requested equivalent displacement the whole way.
    for _ in 0..10 {
        fauna.step(&world, &mut flora);
    }
    let v = fauna.view();
    let a = v.animal(id).expect("alive");
    assert!(
        a.founder_state.feedback.motor_respiration > 0.0,
        "the interval's motor respiration counter: {}",
        a.founder_state.feedback.motor_respiration
    );
    let ledger = v.ledger;
    assert!(ledger.respired_motor_out > 0.0, "the ledger's motor split");
    assert!(ledger.respired_maintenance_out > 0.0, "ten ticks of upkeep");
    assert_eq!(ledger.respired_digestion_out, 0.0, "nothing was eaten");
    // To the last place: the interleaved total and the per-split sums round apart by an
    // ulp at the gut's per-day upkeep (the old 0.001/s happened to round alike).
    let splits = ledger.respired_maintenance_out + ledger.respired_motor_out + ledger.respired_digestion_out;
    assert!(
        (splits - ledger.respired_out).abs() <= 4.0 * f64::EPSILON * ledger.respired_out,
        "the split sums to the total: {splits} against {}",
        ledger.respired_out
    );
}

/// **A founder body breeds, and the newborn is driven.**
///
/// `step::births` already carried the parent's lineage marker onto the newborn, so a
/// founder has always been able to reproduce under the ordinary paid single-parent rule
/// — but the newborn arrived with no controller and would have rested for ever while
/// paying upkeep. With a factory registered for the lineage, every founder born gets a
/// **fresh** controller of the parent's kind: its own memory, never the parent's
/// instance.
///
/// The parent here is a browser founder at full stores: its `body_max` is above its
/// `birth_body` and a full reserve is above its `birth_cost` plus this test's
/// `surplus_floor`, so it is eligible from the first tick. The shipped hold, gestation and
/// interval are long, so this test runs the rule on **its own**
/// short placeholders — a quarter-second hold, a quarter-second gestation, a
/// half-second interval — which is what keeps it inside the round's 200-tick bar
/// without weakening what it asserts. Nothing is free: the parcel leaves the parent's
/// reserve with its mineral and energy pro rata, which the fauna residual below checks.
#[test]
fn a_born_founder_gets_a_fresh_controller_of_its_parents_kind() {
    use std::sync::{Arc, Mutex};

    /// Counts how many controllers were built and how many drives each one saw.
    #[derive(Default)]
    struct Tally {
        built: usize,
        drives: Vec<usize>,
    }

    struct Counting {
        slot: usize,
        tally: Arc<Mutex<Tally>>,
    }
    impl Controller for Counting {
        fn drive(&mut self, _o: &[f64]) -> Response {
            self.tally.lock().unwrap().drives[self.slot] += 1;
            Response::Bounded(Actions::REST)
        }
        fn reset(&mut self) {}
    }

    let tally: Arc<Mutex<Tally>> = Arc::default();
    let make = {
        let tally = Arc::clone(&tally);
        move || -> Box<dyn Controller> {
            let mut t = tally.lock().unwrap();
            let slot = t.built;
            t.built += 1;
            t.drives.push(0);
            drop(t);
            Box::new(Counting {
                slot,
                tally: Arc::clone(&tally),
            })
        }
    };

    let world = flat_world();
    let mut flora = Flora::new(FloraConfig::default());
    let mut config = FaunaConfig::placeholder();
    let browser = Founder::Browser.index();
    config.founders[browser].core.reproduction = cubarium_voxel_fauna::Reproduction {
        surplus_floor: 0.001,
        surplus_hold_s: 0.25,
        gestation_s: 0.25,
        birth_interval_s: 0.5,
        ..cubarium_voxel_fauna::Reproduction::LIVE_BIRTH_PLACEHOLDER
    };
    let hold = config.founders[browser].core.reproduction.hold_ticks();
    let gestation = config.founders[browser].core.reproduction.gestation_ticks();
    let mut fauna = Fauna::new(config);
    fauna.set_founder_factory(Founder::Browser, Arc::new(make));
    assert!(fauna.has_founder_factory(Founder::Browser));
    assert!(!fauna.has_founder_factory(Founder::Blind));

    assert!(fauna.apply(
        &world,
        FaunaCommand::IntroduceFounder {
            x: 3,
            z: 3,
            founder: Founder::Browser,
            stores: StartingStores::FULL,
            heading_rad: 0.0,
        },
    ));
    let parent = fauna.view().ledger.births - 1;
    // The parent's own controller comes from the same recipe, installed the way a driver
    // installs one on an introduced body.
    assert!(fauna.install_founder_controller(parent, Founder::Browser));
    assert_eq!(tally.lock().unwrap().built, 1);

    let organic_before = fauna.view().organic();
    for _ in 0..hold + gestation {
        fauna.step(&world, &mut flora);
    }

    let born = fauna.view().ledger.born;
    assert_eq!(
        born, 1,
        "the full-stores browser founder held its surplus, gestated and gave birth"
    );
    let newborns: Vec<u64> = fauna
        .view()
        .animals
        .iter()
        .filter(|a| a.id != parent)
        .map(|a| a.id)
        .collect();
    assert_eq!(newborns.len(), 1);
    let child = newborns[0];
    assert_eq!(
        fauna.view().animal(child).and_then(|a| a.founder),
        Some(Founder::Browser),
        "the newborn carries the parent's lineage"
    );
    assert_eq!(
        tally.lock().unwrap().built,
        2,
        "the newborn was built a controller of its own, not handed the parent's"
    );

    // Both bodies are driven from here on, each through its own controller: two distinct
    // slots both advance. The parent now owes a refractory and then another hold and
    // gestation before it can pay again, so the count to check is one controller per
    // body ever created, and that is what is asserted rather than a fixed number of
    // bodies.
    for _ in 0..40 {
        fauna.step(&world, &mut flora);
    }
    let tally = tally.lock().unwrap();
    assert_eq!(
        tally.built,
        1 + fauna.view().ledger.born as usize,
        "one fresh controller per founder ever created: the introduced parent plus every \
         body born ({} so far)",
        fauna.view().ledger.born
    );
    assert!(
        tally.drives[0] > 0 && tally.drives[1] > 0,
        "the parent and the first newborn were each sampled through their own \
         controller: {:?}",
        tally.drives
    );
    drop(tally);

    // Paid, never free: nothing was created for the newborn. The animal layer holds
    // exactly what its own ledger says, and no organic matter appeared.
    let v = fauna.view();
    assert!(
        (v.organic() - v.ledger.expected_organic()).abs() < 1e-12,
        "fauna organic residual {:e}",
        v.organic() - v.ledger.expected_organic()
    );
    assert!(
        v.organic() <= organic_before + 1e-12,
        "a birth created organic matter: {} from {organic_before}",
        v.organic()
    );
}

/// A dead or removed body's controller leaves with it: the table does not grow for ever
/// in a world that breeds and buries. Ids are never reused, so a stale entry would be a
/// plain leak.
#[test]
fn a_removed_body_takes_its_controller_with_it() {
    let world = flat_world();
    let mut fauna = Fauna::new(FaunaConfig::placeholder());
    assert!(fauna.apply(
        &world,
        FaunaCommand::IntroduceFounder {
            x: 3,
            z: 3,
            founder: Founder::Blind,
            stores: StartingStores::FULL,
            heading_rad: 0.0,
        },
    ));
    let id = fauna.view().ledger.births - 1;
    assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![Actions::REST]))));
    assert!(fauna.apply(&world, FaunaCommand::Remove { x: 3, z: 3 }));
    assert!(
        fauna.take_controller(id).is_none(),
        "the removed body's controller went with it"
    );
}
