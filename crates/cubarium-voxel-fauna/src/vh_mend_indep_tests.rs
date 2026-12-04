//! Independent requirement checks; reuse construction helpers, never the earlier assertions.
use super::*;

fn scene(adults: usize, pups: u32) -> (World, Fauna, Vec<u64>, Vec<u64>) {
    let (w, mut f, ids, young) = den_scene(adults, pups);
    let pk = f.config_mut().founders[CH.index()].pack.as_mut().unwrap();
    pk.provision_reserve_fraction = 0.5;
    pk.regurgitate_reserve_fraction = 0.4;
    pk.provision_efficiency = 1.0;
    pk.den_radius_m = 0.5;
    pk.rest_radius_m = 0.25;
    pk.tactics.lie_up_wound = 0.3;
    pk.tactics.hunt_again_wound = 0.1;
    pk.tactics.give_up_wound = 0.6;
    pk.tactics.desperate_s = 2.0;
    pk.tactics.commit_value = -1.0e6;
    pk.tactics.give_up_value = -1.0e6;
    for &id in ids.iter().chain(&young) {
        let mut a = animal_mut(&mut f, id);
        a.reserve = 0.0;
        a.emergency = false;
        a.pose.y_m = crate::surface_m(SURFACE_Y, VOXEL_M);
    }
    let teachers = f.config.teachers;
    for &id in &ids {
        f.controllers
            .set(id, crate::controller::heuristic(CH, teachers));
    }
    f.tick = 100;
    (w, f, ids, young)
}

fn ration(f: &mut Fauna, giver: u64, amount: f64) {
    let rate = amount / (animal(f, giver).body * crate::DT);
    f.config_mut().founders[CH.index()]
        .pack
        .as_mut()
        .unwrap()
        .provision_rate_per_s = rate;
}

fn sample(f: &mut Fauna, w: &World, h: u64, prey: &[u64]) -> Actions {
    sees(f, h, prey);
    decide(f, w, &Flora::new(FloraConfig::default()), h)
}

fn hunting_scene() -> (World, Fauna, u64, u64) {
    let (w, mut f, ids, _) = scene(1, 0);
    let h = ids[0];
    let a = animal(&f, h);
    place(&mut f, h, a.pose.x, a.pose.z, EAST);
    animal_mut(&mut f, h).pose.y_m = crate::surface_m(SURFACE_Y, VOXEL_M);
    let prey = calf(&mut f, &w, a.pose.x + 6.0, a.pose.z);
    wounded(&mut f, h);
    starve(&mut f, h);
    (w, f, h, prey)
}

fn committed(f: &Fauna, h: u64, prey: u64) -> bool {
    f.side()
        .hounds
        .get(&h)
        .is_some_and(|m| m.committed && m.target == Some(prey))
}

// Exercise the actual ground motor, without metabolism or controller scheduling obscuring
// the route choice. The starvation clock is disabled explicitly for these short walks.
fn walk(f: &mut Fauna, w: &World, id: u64, act: Actions) {
    let a = animal(f, id);
    let p = f.config.founder(CH);
    let (mut pose, mut y) = (a.pose, a.site.y);
    crate::body::resolve_motion(
        &w.view(),
        &mut pose,
        &mut y,
        &f.config.body_manifest(CH, a.body),
        &p.body_at(a.body),
        p.wade_depth_m(&p.body_at(a.body)),
        p.step_limits(VOXEL_M),
        f.config.life.wall_friction,
        act,
    );
    let mut a = animal_mut(f, id);
    a.pose = pose;
    a.site = Site {
        x: (pose.x / VOXEL_M).floor() as u32,
        y,
        z: (pose.z / VOXEL_M).floor() as u32,
    };
}

#[test]
fn lean_home() {
    let (w, mut f, ids, _) = scene(1, 0);
    let h = ids[0];
    let p = &mut f.config_mut().founders[CH.index()];
    p.cruise_body_lengths_per_s = 2.0 / p.adult_length_m;
    p.yaw_cap_rad_per_s = std::f64::consts::PI;
    edit_tac(&mut f, |t| t.desperate_s = f64::INFINITY);
    let (cx, cz) = crate::pack::centre(den(), VOXEL_M);
    place(&mut f, h, cx + 3.0, cz, WEST);
    animal_mut(&mut f, h).pose.y_m = crate::surface_m(SURFACE_Y, VOXEL_M);
    wounded(&mut f, h);
    starve(&mut f, h);
    let i = index(&f, h);
    assert!(
        !f.lane(|cx| crate::pack::must_walk_home(cx, i, &w.view())),
        "fixture: no reserve for budgeted trip"
    );
    for _ in 0..240 {
        f.tick += 1;
        let act = sample(&mut f, &w, h, &[]);
        walk(&mut f, &w, h, act);
    }
    let pk = f.config.founder(CH).pack.unwrap();
    assert!(
        den_distance(&f, h) <= pk.rest_radius_m.min(pk.den_radius_m),
        "lean hound must reach den, distance={}",
        den_distance(&f, h)
    );
    let act = sample(&mut f, &w, h, &[]);
    assert_eq!(act.forward, 0.0, "at den it rests");
    assert!(f.side().lying_up.contains_key(&h));
    assert_eq!(f.side().hounds[&h].target, None);
}

#[test]
fn howl_before_home() {
    let (w, mut f, ids, _) = scene(1, 0);
    let h = ids[0];
    edit_tac(&mut f, |t| {
        t.desperate_s = f64::INFINITY;
        t.heed_howl = true;
        t.howl_keep_s = 10.0;
        t.follow_m = 0.2;
    });
    let (cx, cz) = crate::pack::centre(den(), VOXEL_M);
    place(&mut f, h, cx + 3.0, cz, EAST);
    animal_mut(&mut f, h).pose.y_m = crate::surface_m(SURFACE_Y, VOXEL_M);
    wounded(&mut f, h);
    starve(&mut f, h);
    // A regroup howl heard from a kill east of it, opposite its den.
    let tick = f.tick;
    f.side_mut(|s| {
        s.heard.insert(
            h,
            crate::calls::Heard {
                records: vec![crate::calls::CallRecord {
                    kind: REGROUP_HOWL as u8,
                    relation: crate::calls::PACKMATE,
                    x: cx + 6.0,
                    z: cz,
                    tick,
                    loudness: 1.0,
                    proximity: 0.5,
                    ..Default::default()
                }],
            },
        );
    });
    let act = sample(&mut f, &w, h, &[]);
    let before = animal(&f, h).pose.x;
    walk(&mut f, &w, h, act);
    assert!(
        animal(&f, h).pose.x > before,
        "hungry laid-up hound walks toward howl before den: {act:?}"
    );
    assert_eq!(f.side().hounds[&h].target, None);
}

#[test]
fn ration_order() {
    // Run identical scarcity through stomach regurgitation and reserve fallback.
    for stomach in [true, false] {
        let (w, mut f, ids, pups) = scene(3, 2);
        let (giver, less_hungry, hungriest) = (ids[0], ids[1], ids[2]);
        for &id in &ids[1..] {
            wounded(&mut f, id);
        }
        animal_mut(&mut f, less_hungry).reserve = 0.2 * cap(&f, less_hungry);
        for &p in &pups {
            animal_mut(&mut f, p).reserve = 0.0;
        }
        animal_mut(&mut f, pups[0]).eating = true;
        // Fill the begging pup's remaining room with exactly one ration.
        let room = if stomach {
            f.config.founder(CH).gut.capacity(animal(&f, pups[0]).body)
        } else {
            cap(&f, pups[0])
        };
        ration(&mut f, giver, room);
        animal_mut(&mut f, giver).reserve = cap(&f, giver);
        if stomach {
            meal_in(&mut f, giver, 3.0 * room);
        }
        let received = |f: &Fauna, id| {
            if stomach {
                animal(f, id).stomach.organic()
            } else {
                animal(f, id).reserve
            }
        };
        let before = received(&f, less_hungry);
        provision_once(&mut f, &w);
        assert!(
            (received(&f, pups[0]) - room).abs() < 1e-9,
            "begging pup takes short ration, stomach={stomach}"
        );
        assert!(
            received(&f, hungriest).abs() <= 1e-9 * room,
            "wounded waits behind begging pup"
        );
        assert!((received(&f, less_hungry) - before).abs() <= 1e-9 * room);
        assert_eq!(received(&f, pups[1]), 0.0, "sated pup waits");
        provision_once(&mut f, &w);
        assert!(
            received(&f, hungriest) > 0.0,
            "hungriest wounded fed before sated pup, stomach={stomach}"
        );
        assert!(
            (received(&f, less_hungry) - before).abs() <= 1e-9 * room,
            "hungriest wounded first, regardless of id"
        );
        assert_eq!(received(&f, pups[1]), 0.0, "wounded fed before sated pup");
    }
}

#[test]
fn receiver_eligibility() {
    for stomach in [true, false] {
        // Control: hungry adult; positive: lying-up adult; negative: outside den; negative: latch off.
        for (laid_up, eating, outside, fed) in [
            (false, true, false, false),
            (true, true, false, true),
            (true, true, true, false),
            (true, false, false, false),
        ] {
            let (w, mut f, ids, _) = scene(2, 0);
            let (g, h) = (ids[0], ids[1]);
            if laid_up {
                wounded(&mut f, h);
            }
            animal_mut(&mut f, h).eating = eating;
            if outside {
                let a = animal(&f, h);
                place(&mut f, h, a.pose.x + 2.0, a.pose.z, EAST);
            }
            animal_mut(&mut f, g).reserve = cap(&f, g);
            if stomach {
                meal_in(&mut f, g, 0.01);
            }
            ration(&mut f, g, 0.01);
            provision_once(&mut f, &w);
            let got = if stomach {
                animal(&f, h).stomach.organic()
            } else {
                animal(&f, h).reserve
            };
            assert_eq!(
                got > 0.0,
                fed,
                "receiver eligibility: laid_up={laid_up}, eating={eating}, outside={outside}, stomach={stomach}"
            );
        }
    }
}

#[test]
fn giver_floors() {
    for stomach in [true, false] {
        for fraction in [0.39, 0.49, 0.51] {
            let (w, mut f, ids, _) = scene(2, 0);
            let (g, h) = (ids[0], ids[1]);
            wounded(&mut f, h);
            let reserve = fraction * cap(&f, g);
            animal_mut(&mut f, g).reserve = reserve;
            if stomach {
                meal_in(&mut f, g, 0.01);
            }
            let amount = cap(&f, g);
            ration(&mut f, g, amount);
            provision_once(&mut f, &w);
            let got = if stomach {
                animal(&f, h).stomach.organic()
            } else {
                animal(&f, h).reserve
            };
            let floor = if stomach { 0.4 } else { 0.5 };
            assert_eq!(
                got > 0.0,
                fraction > floor,
                "giver floor: stomach={stomach}, reserve fraction={fraction}"
            );
            if fraction < floor {
                assert_eq!(animal(&f, g).reserve, reserve, "lean giver keeps reserve");
                if stomach {
                    assert_eq!(
                        animal(&f, g).stomach.organic(),
                        0.01,
                        "lean giver keeps meal"
                    );
                }
            } else if !stomach {
                assert!(
                    animal(&f, g).reserve >= floor * cap(&f, g) - 1e-9,
                    "transfer cannot cross reserve floor"
                );
            }
        }
    }
}

#[test]
fn feeding_heals() {
    let (w, mut f, ids, _) = scene(2, 0);
    let (g, h) = (ids[0], ids[1]);
    wounded(&mut f, h);
    edit_tac(&mut f, |t| t.desperate_s = f64::INFINITY);
    f.config_mut().predation.wound_heal_per_s = 10.0;
    f.config_mut().predation.heal_cost = 0.01;
    // The fed reserve stands at a quarter of the cap: no healing floor here (CARE-COSTS's
    // floor is its own rule, tested in tests/it/heal_floor.rs).
    f.config_mut().predation.heal_reserve_floor = 0.0;
    let a = animal(&f, h);
    let prey = calf(&mut f, &w, a.pose.x + 6.0, a.pose.z);
    sample(&mut f, &w, h, &[prey]);
    assert!(!committed(&f, h, prey), "wound bars hunt before feeding");
    animal_mut(&mut f, g).reserve = cap(&f, g);
    let amount = cap(&f, h) * 0.25;
    ration(&mut f, g, amount);
    provision_once(&mut f, &w);
    assert!(animal(&f, h).reserve > 0.0, "pack pays for healing");
    f.config_mut().founders[CH.index()]
        .pack
        .as_mut()
        .unwrap()
        .provision_rate_per_s = 0.0;
    f.step(&w, &mut Flora::new(FloraConfig::default()));
    assert!(
        animal(&f, h).wound < tac(&f).hunt_again_wound,
        "fed reserve heals under resume threshold"
    );
    sample(&mut f, &w, h, &[prey]);
    assert!(committed(&f, h, prey), "healed hound may hunt");
}

#[test]
fn configured_desperation() {
    for seconds in [2.0, 5.0] {
        let (w, mut f, h, prey) = hunting_scene();
        edit_tac(&mut f, |t| t.desperate_s = seconds);
        sample(&mut f, &w, h, &[prey]);
        let start = f.side().hounds[&h].starving_tick;
        assert_eq!(f.side().hounds[&h].target, None, "no hunt at once");
        let duration = cubarium_voxel::ticks_at_least_one(seconds);
        f.tick = start + duration - 1;
        sample(&mut f, &w, h, &[prey]);
        assert_eq!(
            f.side().hounds[&h].target,
            None,
            "no hunt before configured deadline ({seconds}s)"
        );
        f.tick += 1;
        sample(&mut f, &w, h, &[prey]);
        assert!(
            committed(&f, h, prey),
            "commit at configured deadline ({seconds}s)"
        );
    }
    let (w, mut f, h, prey) = hunting_scene();
    edit_tac(&mut f, |t| {
        t.desperate_s = 0.0;
        t.commit_value = f64::MAX;
    });
    sample(&mut f, &w, h, &[prey]);
    assert!(
        !committed(&f, h, prey),
        "desperation still respects commit value floor"
    );
}

#[test]
fn desperation_survives_a_bite() {
    // Stomach intake and a reserve fallback must both leave a desperate hound hunting.
    for stomach in [true, false] {
        let (w, mut f, h, prey) = hunting_scene();
        sample(&mut f, &w, h, &[prey]);
        let start = f.side().hounds[&h].starving_tick;
        f.tick += cubarium_voxel::ticks_at_least_one(tac(&f).desperate_s);
        sample(&mut f, &w, h, &[prey]);
        assert!(committed(&f, h, prey), "fixture: desperate hunt");
        if stomach {
            meal_in(&mut f, h, 0.01);
        } else {
            animal_mut(&mut f, h).reserve += 0.01;
        }
        assert!(animal(&f, h).emergency, "a bite leaves the latch on");
        f.tick += 1;
        sample(&mut f, &w, h, &[prey]);
        assert!(f.side().hounds[&h].desperate, "intake cannot clear desperation");
        assert_eq!(f.side().hounds[&h].starving_tick, start);
        assert!(committed(&f, h, prey), "still hunting, not barred by its wound");
    }
}

#[test]
fn desperate_chase() {
    let (w, mut f, h, prey) = hunting_scene();
    edit_tac(&mut f, |t| t.desperate_s = 0.0);
    sample(&mut f, &w, h, &[prey]);
    assert!(committed(&f, h, prey), "fixture: committed");
    animal_mut(&mut f, h).wound = 0.7;
    f.tick += 1;
    sample(&mut f, &w, h, &[prey]);
    assert!(
        committed(&f, h, prey),
        "wound alone cannot end desperate chase"
    );
    assert_eq!(f.ledger.hound_give_ups, 0);
    animal_mut(&mut f, h).emergency = false;
    f.tick += 1;
    sample(&mut f, &w, h, &[prey]);
    assert_eq!(
        f.side().hounds[&h].target,
        None,
        "out of emergency wound ends chase"
    );
    assert_eq!(f.side().hounds[&h].starving_tick, 0);
    assert!(!f.side().hounds[&h].desperate, "latch-off clears desperation");
    animal_mut(&mut f, h).wound = tac(&f).hunt_again_wound;
    f.tick += 1;
    sample(&mut f, &w, h, &[prey]);
    assert!(f.side().lying_up.contains_key(&h));
    assert_eq!(f.side().hounds[&h].target, None, "barred at hunt-again level");
    // A new emergency needs the full configured delay again.
    edit_tac(&mut f, |t| t.desperate_s = 2.0);
    starve(&mut f, h);
    f.tick += 1;
    sample(&mut f, &w, h, &[prey]);
    assert_eq!(f.side().hounds[&h].starving_tick, f.tick);
    assert!(!f.side().hounds[&h].desperate);
    assert_eq!(f.side().hounds[&h].target, None);
}

#[test]
fn clock_resets() {
    for stomach in [true, false] {
        let (w, mut f, h, prey) = hunting_scene();
        sample(&mut f, &w, h, &[prey]);
        let duration = cubarium_voxel::ticks_at_least_one(tac(&f).desperate_s);
        f.tick += duration - 1;
        if stomach {
            // VH-CLOCK: a meal that builds reserve.
            let built = 2.0 * tac(&f).clock_reset_reserve * cap(&f, h);
            animal_mut(&mut f, h).reserve += built;
        } else {
            animal_mut(&mut f, h).emergency = false;
        }
        sample(&mut f, &w, h, &[prey]);
        assert_eq!(
            f.side().hounds[&h].starving_tick,
            0,
            "food or emergency-off resets clock"
        );
        assert_eq!(
            f.side().hounds[&h].target,
            None,
            "still wounded: lies up after reset"
        );
        starve(&mut f, h);
        f.tick += 1;
        let restarted = f.tick;
        sample(&mut f, &w, h, &[prey]);
        assert_eq!(f.side().hounds[&h].starving_tick, restarted);
        f.tick = restarted + duration - 1;
        sample(&mut f, &w, h, &[prey]);
        assert_eq!(
            f.side().hounds[&h].target,
            None,
            "full configured delay after reset"
        );
        f.tick += 1;
        sample(&mut f, &w, h, &[prey]);
        assert!(committed(&f, h, prey), "hunts after full restarted delay");
    }
    // A reserve fallback transfer resets the clock even with the emergency latch on.
    let (w, mut f, ids, _) = scene(2, 0);
    let (g, h) = (ids[0], ids[1]);
    wounded(&mut f, h);
    starve(&mut f, h);
    sample(&mut f, &w, h, &[]);
    animal_mut(&mut f, g).reserve = cap(&f, g);
    // VH-CLOCK: a transfer that builds the reserve past `clock_reset_reserve`.
    let amount = 2.0 * tac(&f).clock_reset_reserve * cap(&f, h);
    ration(&mut f, g, amount);
    provision_once(&mut f, &w);
    assert!(animal(&f, h).reserve > 0.0);
    assert!(animal(&f, h).emergency && animal(&f, h).stomach.organic() == 0.0);
    f.tick += 1;
    sample(&mut f, &w, h, &[]);
    assert_eq!(
        f.side().hounds[&h].starving_tick,
        0,
        "reserve fallback leaving emergency on resets clock"
    );
    f.tick += 1;
    sample(&mut f, &w, h, &[]);
    assert_eq!(
        f.side().hounds[&h].starving_tick,
        f.tick,
        "unchanged reserve restarts clock"
    );
}

#[test]
fn digesting_residue_does_not_delay_desperation() {
    // Both lossy digestion and a fully retained transfer must leave the clock running.
    for retained in [0.5, 1.0] {
        let (w, mut f, h, prey) = hunting_scene();
        meal_in(&mut f, h, 0.03);
        sample(&mut f, &w, h, &[prey]);
        let start = f.side().hounds[&h].starving_tick;
        assert_eq!(
            start, f.tick,
            "existing residue does not prevent the clock starting"
        );
        let duration = cubarium_voxel::ticks_at_least_one(tac(&f).desperate_s);
        for (elapsed, residue) in [(duration - 1, 0.02), (duration, 0.01)] {
            let before = animal(&f, h);
            let moved = before.stomach.organic() - residue;
            meal_in(&mut f, h, residue);
            animal_mut(&mut f, h).reserve += retained * moved;
            let after = animal(&f, h);
            assert!(after.reserve > before.reserve);
            assert!(after.stomach.organic() + after.reserve
                <= before.stomach.organic() + before.reserve);
            assert!(after.emergency && after.stomach.organic() > 0.0);
            f.tick = start + elapsed;
            sample(&mut f, &w, h, &[prey]);
            assert_eq!(
                f.side().hounds[&h].starving_tick,
                start,
                "digestion does not reset clock"
            );
            assert_eq!(
                committed(&f, h, prey),
                elapsed == duration,
                "hunts at configured deadline with residue still digesting"
            );
        }
    }
}

#[test]
fn fallback_feed_resets_clock_while_stomach_drains() {
    let (w, mut f, ids, _) = scene(2, 0);
    let (giver, h) = (ids[0], ids[1]);
    wounded(&mut f, h);
    starve(&mut f, h);
    meal_in(&mut f, h, 0.03);
    sample(&mut f, &w, h, &[]);
    let before = animal(&f, h);
    assert!(f.side().hounds[&h].starving_tick > 0);
    let duration = cubarium_voxel::ticks_at_least_one(tac(&f).desperate_s);
    f.tick += duration - 1;
    meal_in(&mut f, h, 0.02);
    animal_mut(&mut f, giver).reserve = cap(&f, giver);
    // VH-CLOCK: enough to build the reserve past `clock_reset_reserve`.
    let amount = 0.02 + 2.0 * tac(&f).clock_reset_reserve * cap(&f, h);
    ration(&mut f, giver, amount);
    provision_once(&mut f, &w);
    let after = animal(&f, h);
    assert!(after.stomach.organic() < before.stomach.organic());
    assert!(after.reserve - before.reserve
        > before.stomach.organic() - after.stomach.organic());
    assert!(after.emergency, "fixture: fallback leaves the latch on");
    sample(&mut f, &w, h, &[]);
    assert_eq!(
        f.side().hounds[&h].starving_tick,
        0,
        "net intake resets the clock even though the stomach fell"
    );
}

#[test]
fn intake_rounding_does_not_reset_clock() {
    for stomach in [true, false] {
        let (w, mut f, h, prey) = hunting_scene();
        meal_in(&mut f, h, 0.03);
        animal_mut(&mut f, h).reserve = 0.01;
        sample(&mut f, &w, h, &[prey]);
        let start = f.side().hounds[&h].starving_tick;
        if stomach {
            meal_in(&mut f, h, f64::from_bits(0.03_f64.to_bits() + 1));
        } else {
            animal_mut(&mut f, h).reserve = f64::from_bits(0.01_f64.to_bits() + 1);
        }
        f.tick += cubarium_voxel::ticks_at_least_one(tac(&f).desperate_s);
        sample(&mut f, &w, h, &[prey]);
        assert_eq!(f.side().hounds[&h].starving_tick, start);
        assert!(committed(&f, h, prey), "rounding cannot postpone desperation");
    }
}

#[test]
fn regurgitated_feed_resets_clock_once_it_builds_reserve() {
    let (w, mut f, ids, _) = scene(2, 0);
    let (giver, h) = (ids[0], ids[1]);
    wounded(&mut f, h);
    starve(&mut f, h);
    meal_in(&mut f, h, 0.01);
    sample(&mut f, &w, h, &[]);
    let duration = cubarium_voxel::ticks_at_least_one(tac(&f).desperate_s);
    f.tick += duration - 1;
    animal_mut(&mut f, giver).reserve = cap(&f, giver);
    meal_in(&mut f, giver, 1.0);
    ration(&mut f, giver, 0.02);
    provision_once(&mut f, &w);
    assert!(
        animal(&f, h).stomach.organic() > 0.01,
        "fixture: regurgitation adds to residue"
    );
    assert!(
        animal(&f, h).emergency,
        "fixture: emergency latch remains on"
    );
    let start = f.side().hounds[&h].starving_tick;
    sample(&mut f, &w, h, &[]);
    // VH-CLOCK: in the stomach it is no meal yet; digested into the reserve it is.
    assert_eq!(f.side().hounds[&h].starving_tick, start, "undigested: the clock runs on");
    let built = 2.0 * tac(&f).clock_reset_reserve * cap(&f, h);
    animal_mut(&mut f, h).reserve += built;
    f.tick += 1;
    sample(&mut f, &w, h, &[]);
    assert_eq!(
        f.side().hounds[&h].starving_tick,
        0,
        "regurgitation resets clock once it builds reserve"
    );
    f.tick += 1;
    sample(&mut f, &w, h, &[]);
    assert_eq!(
        f.side().hounds[&h].starving_tick,
        f.tick,
        "remaining meal does not hold clock off"
    );
}

#[test]
fn saved_clock() {
    let (w, mut f, h, prey) = hunting_scene();
    meal_in(&mut f, h, 0.03);
    animal_mut(&mut f, h).reserve = 0.01;
    sample(&mut f, &w, h, &[prey]);
    let start = f.side().hounds[&h].starving_tick;
    f.tick += cubarium_voxel::ticks_at_least_one(tac(&f).desperate_s) - 1;
    let bytes = f.save();
    let mut loaded = Fauna::load(&bytes).expect("running clock save loads");
    assert_eq!(
        loaded.side().hounds[&h].starving_tick,
        start,
        "save retains running clock"
    );
    assert_eq!(
        loaded.side().hounds[&h].starving_floor,
        f.side().hounds[&h].starving_floor
    );
    sample(&mut loaded, &w, h, &[prey]);
    assert_eq!(
        loaded.side().hounds[&h].target,
        None,
        "loaded clock has one tick remaining"
    );
    loaded.tick += 1;
    sample(&mut loaded, &w, h, &[prey]);
    assert!(
        committed(&loaded, h, prey),
        "load must not restart elapsed clock"
    );

    let mut desperate_loaded = Fauna::load(&loaded.save()).expect("desperate save loads");
    assert!(desperate_loaded.side().hounds[&h].desperate);
    meal_in(&mut desperate_loaded, h, 0.04);
    desperate_loaded.tick += 1;
    sample(&mut desperate_loaded, &w, h, &[prey]);
    assert!(desperate_loaded.side().hounds[&h].desperate);
    assert!(committed(&desperate_loaded, h, prey), "saved desperation survives intake");

    fn remove_field(v: &mut ciborium::Value, name: &str) -> usize {
        match v {
            ciborium::Value::Map(fields) => {
                let before = fields.len();
                fields.retain(|(k, _)| k.as_text() != Some(name));
                before - fields.len()
                    + fields
                        .iter_mut()
                        .map(|(_, v)| remove_field(v, name))
                        .sum::<usize>()
            }
            ciborium::Value::Array(vs) => vs.iter_mut().map(|v| remove_field(v, name)).sum(),
            _ => 0,
        }
    }
    let (mut old, rest): (ciborium::Value, &[u8]) =
        cubarium_voxel::statecodec::decode_prefix(&bytes).unwrap();
    assert!(rest.is_empty());
    assert!(remove_field(&mut old, "desperate") > 0, "fixture removes desperation latch");
    let without_desperation = Fauna::load(&cubarium_voxel::statecodec::encode(&old))
        .expect("save without desperation latch loads");
    assert!(!without_desperation.side().hounds[&h].desperate);
    assert_eq!(without_desperation.side().hounds[&h].starving_tick, start);
    assert!(
        remove_field(&mut old, "starving_floor") > 0,
        "fixture removes the floor"
    );
    let mut no_sample = Fauna::load(&cubarium_voxel::statecodec::encode(&old))
        .expect("save without the reserve floor loads");
    assert_eq!(no_sample.side().hounds[&h].starving_floor, None);
    sample(&mut no_sample, &w, h, &[prey]);
    assert_eq!(
        no_sample.side().hounds[&h].starving_tick,
        start,
        "missing floor preserves elapsed clock"
    );
    assert!(
        remove_field(&mut old, "starving_tick") > 0,
        "fixture removes clock"
    );
    let mut old_loaded = Fauna::load(&cubarium_voxel::statecodec::encode(&old))
        .expect("old save without clock loads");
    assert_eq!(
        old_loaded.side().hounds[&h].starving_tick,
        0,
        "old save has no running clock"
    );
    let now = old_loaded.tick;
    sample(&mut old_loaded, &w, h, &[prey]);
    assert_eq!(old_loaded.side().hounds[&h].starving_tick, now);
    assert_eq!(
        old_loaded.side().hounds[&h].target,
        None,
        "old save starts a fresh full delay"
    );
}
