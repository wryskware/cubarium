//! Independent requirements checks for waste and latrines (2026-10-26).
//! Explicit knobs, conserved fixture transfers, no long digestion or aging runs.
use ciborium::Value;
use cubarium_voxel::{Command as WorldCommand, Config as WorldConfig, Material, TICK_HZ, World};
use cubarium_voxel_colony::{self as colony, BuildingKind, Dest, Job, JobKind, SiteCell, Urge};
use cubarium_voxel_fauna::{Animal, Bowel, Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Taken};
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig, edit::At, saved, staged::Residuals};

const V: f64 = 0.25;
const W: u32 = 48;
const D: u32 = 16;
const Y: u32 = 2;
const Z: u32 = 6;
const VOID_S: f64 = 0.2; // game seconds
const WASTE: Taken = Taken {
    organic: 0.5,
    mineral: 0.001,
    energy: 0.02,
};

fn scene(edit: impl FnOnce(&mut FaunaConfig)) -> Sim {
    scene_with_day(60_000.0, edit)
}

fn scene_with_day(day_s: f64, edit: impl FnOnce(&mut FaunaConfig)) -> Sim {
    let mut w = World::empty(WorldConfig {
        width: W,
        height: 8,
        depth: D,
        voxel_m: V,
        seed: 83,
        day: cubarium_voxel::weather::DayClock {
            mode: cubarium_voxel::weather::DayMode::Off,
            length_min: day_s / 60.0,
            ..Default::default()
        },
        ..Default::default()
    });
    for x in 0..W {
        for z in 0..D {
            for y in 1..=Y {
                w.apply(WorldCommand::SetMaterial {
                    x: x.into(),
                    y,
                    z,
                    material: Material::Soil,
                });
            }
        }
    }
    let mut c = FaunaConfig::default();
    c.life.gut_void_s = VOID_S;
    for p in &mut c.founders {
        p.gut.s0 = 0.0;
        p.core.maintenance_per_s = 0.0;
        p.motor_respiration_per_s = 0.0;
    }
    c.founders[Founder::Colonist.index()].bowel = Bowel {
        holds: true,
        threshold_body: 0.001,
        spread: 0.0,
        age_drop: 0.0,
        capacity_x: 1e6,
    };
    c.settlement.trip_margin = 0.0;
    c.settlement.sleep.go_below = 0.0;
    c.settlement.reach_m = 0.1;
    c.settlement.work_search_steps = 200;
    c.settlement.latrine.max_hold_days = 1.0;
    c.settlement.latrine.urgent_after_s = 1.0; // game seconds
    c.settlement.latrine.hold_s = 1000.0; // game seconds
    c.settlement.latrine.use_s = 0.05; // one game tick
    c.settlement.latrine.away_m = 0.5;
    c.settlement.latrine.users = 1;
    edit(&mut c);
    let mut sim = Sim::new(
        w,
        Flora::new(FloraConfig::default()),
        Fauna::new(c),
        SimConfig {
            threads: 1,
            overlap: false,
            water_every: 1,
        },
        None,
    );
    sim.set_mode(ScheduleMode::Static);
    sim
}

fn person(s: &mut Sim, x: u32) -> u64 {
    s.spawn_colonist_arriving(At::Face { x, y: Y, z: Z }, 0.0, 1.0, 0.0)
        .unwrap()
}
fn body(s: &Sim, id: u64) -> Animal {
    *s.fauna().animals().iter().find(|a| a.id == id).unwrap()
}
fn job(s: &Sim, id: u64) -> Job {
    colony::colonist(s.fauna(), id).unwrap().1
}
fn point(x: u32, z: u32) -> [f64; 3] {
    [
        (f64::from(x) + 0.5) * V,
        f64::from(Y + 1) * V,
        (f64::from(z) + 0.5) * V,
    ]
}
fn close(s: &Sim) {
    assert_eq!(
        Residuals::of(s.world(), s.flora(), s.fauna()).out_of(1e-9),
        None
    );
}
fn step(s: &mut Sim) {
    s.step();
    close(s);
}

// Move stores already booked at arrival: never bless a broken total by editing a ledger.
fn fill(s: &mut Sim, id: u64, gut: bool) {
    let mut a = s.fauna_mut().body_mut(id);
    assert!(a.reserve > WASTE.organic && a.mineral > WASTE.mineral && a.energy > WASTE.energy);
    a.reserve -= WASTE.organic;
    a.mineral -= WASTE.mineral;
    a.energy -= WASTE.energy;
    if gut {
        a.gut = WASTE;
    } else {
        a.bowel = WASTE;
        a.bowel_since = a.age_ticks;
    }
    drop(a);
    close(s);
}
fn build(s: &mut Sim, kind: BuildingKind, x: u32) -> u64 {
    colony::place_building(s.fauna_mut(), kind, [x, Y, Z], vec![], 0.0).unwrap()
}
fn until_empty(s: &mut Sim, id: u64) -> Site {
    for _ in 0..200 {
        step(s);
        let a = body(s, id);
        if a.bowel == Taken::default() {
            return a.site;
        }
    }
    panic!(
        "bowel never emptied: {:?}, {:?}",
        body(s, id).bowel,
        job(s, id)
    );
}
fn deposited(s: &Sim) -> Taken {
    let v = s.fauna().view();
    Taken {
        organic: v.ledger.deposited_organic_out,
        mineral: v.ledger.deposited_mineral_out,
        energy: v.ledger.deposited_energy_out,
    }
}
fn equal_amount(a: Taken, b: Taken) {
    for (got, want) in [
        (a.organic, b.organic),
        (a.mineral, b.mineral),
        (a.energy, b.energy),
    ] {
        assert!((got - want).abs() < 1e-9, "got {got}, wanted {want}");
    }
}

#[test]
fn animal_cadence_and_colonist_hold_diverge_only_at_the_void() {
    let mut s = scene(|c| c.founders[Founder::Colonist.index()].bowel.threshold_body = 100.0);
    let human = person(&mut s, 8);
    s.with_layers_mut(|w, _, f| {
        assert!(f.apply(
            w,
            Command::IntroduceFounder {
                x: 20,
                z: Z,
                founder: Founder::Browser,
                stores: StartingStores {
                    body: 1.0,
                    reserve: 1.0
                },
                heading_rad: 0.0,
            }
        ))
    });
    let animal = s.fauna().animals().last().unwrap().id;
    for founder in Founder::ALL {
        assert_eq!(
            s.fauna().config().founder(founder).bowel.holds,
            founder == Founder::Colonist,
            "only colonists hold waste: {founder:?}"
        );
    }
    let period = (VOID_S * f64::from(TICK_HZ)) as u64;
    for id in [human, animal] {
        fill(&mut s, id, true);
        s.fauna_mut().body_mut(id).age_ticks = period - 2;
    }
    step(&mut s);
    assert_eq!(body(&s, animal).gut, WASTE);
    assert_eq!(body(&s, human).gut, WASTE);
    equal_amount(deposited(&s), Taken::default());
    let site = body(&s, animal).site;
    step(&mut s);
    assert_eq!(body(&s, animal).bowel, Taken::default());
    assert_eq!(body(&s, animal).gut, Taken::default());
    assert_eq!(body(&s, human).bowel, WASTE);
    equal_amount(deposited(&s), WASTE);
    assert!((s.flora().view().ground_at(site).unwrap().litter - WASTE.organic).abs() < 1e-9);
    for _ in 0..period {
        step(&mut s);
    }
    assert_eq!(
        body(&s, human).bowel,
        WASTE,
        "subsequent gut cadence must not empty the bowel"
    );
}

#[test]
fn thresholds_vary_by_id_are_repeatable_and_fall_with_age() {
    let mut s = scene(|_| {});
    let id = person(&mut s, 8);
    let mut a = body(&s, id);
    a.body = 20.0;
    a.lifespan_ticks = 1000;
    let b = Bowel {
        holds: true,
        threshold_body: 0.2,
        spread: 0.4,
        age_drop: 0.5,
        capacity_x: 3.0,
    };
    let mut young = Vec::new();
    for id in 0..64 {
        a.id = id;
        a.age_ticks = 0;
        let t = b.threshold(&a);
        assert!(
            (2.4..=5.6).contains(&t),
            "spread stays within its explicit bounds"
        );
        young.push(t);
        a.age_ticks = 800;
        assert!(
            b.threshold(&a) < t,
            "older body must become due on less waste, id {id}"
        );
    }
    assert!(
        young.windows(2).any(|x| x[0] != x[1]),
        "id must affect thresholds"
    );
    for id in (0..64).rev() {
        a.id = id;
        a.age_ticks = 0;
        assert_eq!(
            b.threshold(&a),
            young[id as usize],
            "draw must not depend on call order"
        );
    }
}

#[test]
fn daily_need_covers_many_ids_ages_and_nonorganic_waste() {
    // The daily minimum is a deadline (LATRINE-FIX, decided 2026-10-26): its stages are scheduled back from
    // the day mark, so the daily need is due `urgent_after_s + hold_s` before it.
    let (urgent_s, hold_s) = (0.5, 0.25); // game seconds
    let mut s = scene(|c| {
        let b = &mut c.founders[Founder::Colonist.index()].bowel;
        b.threshold_body = 100.0;
        b.spread = 0.4;
        b.age_drop = 0.5;
        c.settlement.latrine.urgent_after_s = urgent_s;
        c.settlement.latrine.hold_s = hold_s;
    });
    let id = person(&mut s, 8);
    let mut a = body(&s, id);
    a.lifespan_ticks = 1_000_000;
    let day_s = 2.0; // game seconds
    let due_ticks = ((day_s - urgent_s - hold_s) * f64::from(TICK_HZ)).round() as u64;
    for id in 0..32 {
        for age in [100, 400_000, 800_000] {
            for held in [
                WASTE,
                Taken {
                    mineral: 0.001,
                    ..Taken::default()
                },
                Taken {
                    energy: 0.02,
                    ..Taken::default()
                },
            ] {
                a.id = id;
                a.bowel = held;
                a.bowel_since = age;
                a.age_ticks = age + due_ticks - 1;
                assert!(
                    colony::needs::urge(&a, s.fauna().config(), day_s, 50, false, Urge::default())
                        .due_since
                        .is_none()
                );
                a.age_ticks += 1;
                assert!(
                    colony::needs::urge(&a, s.fauna().config(), day_s, 51, false, Urge::default())
                        .due_since
                        .is_some(),
                    "daily need missing: id {id}, age {age}, held {held:?}"
                );
            }
        }
    }
}

#[test]
fn daily_deadline_empties_waste_even_during_a_long_job() {
    let mut s = scene_with_day(2.0, |c| {
        c.founders[Founder::Colonist.index()].bowel.threshold_body = 100.0;
        c.settlement.latrine.urgent_after_s = 600.0; // game seconds; cannot waive the daily minimum
    });
    let ids: Vec<_> = (0..8).map(|_| person(&mut s, 8)).collect();
    for (i, &id) in ids.iter().enumerate() {
        s.fauna_mut().body_mut(id).age_ticks = 1000 + i as u64 * 1000;
        fill(&mut s, id, false);
        colony::set_job(s.fauna_mut(), id, Job::walk_to(30, Z)).unwrap();
    }
    // One full game day plus one boundary tick, never a multi-day grace.
    for _ in 0..=2 * TICK_HZ {
        step(&mut s);
    }
    let late: Vec<_> = ids
        .into_iter()
        .filter(|&id| body(&s, id).bowel.organic > 0.0)
        .collect();
    assert!(
        late.is_empty(),
        "held waste longer than one game day: {late:?}"
    );
}

#[test]
fn due_finishes_work_but_urgent_drops_it() {
    let mut s = scene(|_| {});
    let id = person(&mut s, 8);
    fill(&mut s, id, false);
    colony::set_job(s.fauna_mut(), id, Job::walk_to(30, Z)).unwrap();
    step(&mut s);
    let due = colony::urge(s.fauna(), id).unwrap().due_since.expect("due");
    assert_eq!(
        job(&s, id).kind,
        JobKind::WalkTo,
        "due alone must not interrupt"
    );
    for _ in 0..TICK_HZ + 3 {
        step(&mut s);
    }
    assert!(s.world().tick() >= due + u64::from(TICK_HZ));
    assert_ne!(
        job(&s, id).kind,
        JobKind::WalkTo,
        "urgent must interrupt unfinished work"
    );
    assert!(
        body(&s, id).pose.x < point(30, Z)[0] - V,
        "fixture: it did not arrive"
    );
}

#[test]
fn nearest_latrine_wins_and_one_seat_is_not_double_booked() {
    let mut s = scene(|c| c.settlement.latrine.use_s = 100.0); // game seconds, holds the reservation
    let far = build(&mut s, BuildingKind::Latrine, 18);
    let near = build(&mut s, BuildingKind::Latrine, 9);
    let ids: Vec<_> = (0..3).map(|_| person(&mut s, 8)).collect();
    for &id in &ids {
        fill(&mut s, id, false);
    }
    step(&mut s);
    assert_eq!(job(&s, ids[0]).dest, Some(Dest::Latrine(near)));
    assert_eq!(
        job(&s, ids[1]).dest,
        Some(Dest::Latrine(far)),
        "full nearer latrine is skipped"
    );
    assert!(
        matches!(job(&s, ids[2]).dest, Some(Dest::Away(_))),
        "both latrines full, use away ground"
    );
}

#[test]
fn away_destination_respects_every_camp_kind_and_wrapped_distance() {
    for kind in [
        BuildingKind::Store,
        BuildingKind::Shelter,
        BuildingKind::Workbench,
        BuildingKind::HuntersRack,
    ] {
        let mut s = scene(|c| c.settlement.latrine.away_m = 0.75);
        // Across the seam: ordinary Euclidean distance would mistakenly accept our starting face.
        if kind == BuildingKind::Store {
            colony::place_store(s.fauna_mut(), point(W - 1, Z), V, 100.0).unwrap();
        } else {
            build(&mut s, kind, W - 1);
        }
        let id = person(&mut s, 0);
        fill(&mut s, id, false);
        step(&mut s);
        let Some(Dest::Away(c)) = job(&s, id).dest else {
            panic!("no away destination: {:?}", job(&s, id));
        };
        let dx = (f64::from(c[0]) - f64::from(W - 1)).abs();
        let dz = (f64::from(c[2]) - f64::from(Z)).abs();
        let distance = (dx.min(f64::from(W) - dx) * V).hypot(dz.min(f64::from(D) - dz) * V);
        assert!(
            distance >= 0.75 - 1e-9,
            "too near {kind:?}: {distance} m at {c:?}"
        );
    }
}

#[test]
fn away_destination_avoids_plan_and_unbuilt_blueprint_cells() {
    for blueprint in [false, true] {
        let mut s = scene(|c| c.settlement.latrine.away_m = 0.0);
        let forbidden = [8, Y + 1, Z];
        if blueprint {
            colony::place_building(
                s.fauna_mut(),
                BuildingKind::Latrine,
                [8, Y, Z],
                vec![SiteCell::new(
                    forbidden,
                    colony::plan::PlanTarget::Timber.material(),
                    None,
                )],
                0.0,
            )
            .unwrap();
        } else {
            s.with_layers_mut(|w, _, f| {
                colony::plan::set(
                    f,
                    &w.view(),
                    &[forbidden],
                    colony::plan::PlanTarget::Timber,
                    Some(1),
                )
            })
            .unwrap();
        }
        let id = person(&mut s, 8);
        fill(&mut s, id, false);
        // Construction may first move its occupant off the planned cell.
        for _ in 0..100 {
            step(&mut s);
            if job(&s, id).kind == JobKind::Relieve {
                break;
            }
        }
        let Some(Dest::Away(c)) = job(&s, id).dest else {
            panic!("no away destination: {:?}", job(&s, id));
        };
        assert_ne!(
            [c[0], c[1] + 1, c[2]],
            forbidden,
            "selected ground beneath reserved construction"
        );
    }
}

#[test]
fn latrine_away_and_forced_in_place_deposits_conserve_all_stores() {
    for route in 0..3 {
        let mut s = scene(|c| c.settlement.latrine.away_m = if route == 2 { 100.0 } else { 0.0 });
        let id = person(&mut s, 8);
        let start = body(&s, id).site;
        if route == 0 {
            build(&mut s, BuildingKind::Latrine, 9);
        }
        if route == 2 {
            colony::place_store(s.fauna_mut(), point(8, Z), V, 100.0).unwrap();
        }
        fill(&mut s, id, false);
        let site = until_empty(&mut s, id);
        equal_amount(deposited(&s), WASTE);
        let pit = if route == 0 {
            Site { x: 9, y: Y, z: Z }
        } else {
            site
        };
        assert!(
            (s.flora().view().ground_at(pit).unwrap().litter - WASTE.organic).abs() < 1e-9,
            "the whole bowel must reach its destination soil"
        );
        if route == 2 {
            assert_eq!(site, start);
        }
        for _ in 0..3 {
            step(&mut s);
        }
        equal_amount(deposited(&s), WASTE); // no duplicated request on a later tick
    }
}

#[test]
fn full_bowel_accident_death_and_removal_keep_the_mass() {
    for ending in 0..3 {
        let mut s = scene(|c| {
            c.founders[Founder::Colonist.index()].bowel.threshold_body = 0.0001;
            c.founders[Founder::Colonist.index()].bowel.capacity_x =
                if ending == 0 { 1.0 } else { 1e6 };
        });
        let id = person(&mut s, 8);
        fill(&mut s, id, false);
        let before = body(&s, id);
        if ending == 0 {
            s.fauna_mut().body_mut(id).age_ticks = (VOID_S * f64::from(TICK_HZ)) as u64 - 1;
            colony::set_job(s.fauna_mut(), id, Job::walk_to(30, Z)).unwrap();
            step(&mut s);
            assert_eq!(body(&s, id).bowel, Taken::default());
            equal_amount(deposited(&s), WASTE);
            assert_eq!(s.fauna().view().ledger.bowel_accidents, 1);
        } else if ending == 1 {
            s.fauna_mut().body_mut(id).lifespan_ticks = before.age_ticks + 1;
            step(&mut s);
            assert!(s.fauna().animals().iter().all(|a| a.id != id));
            // REMAINS: the whole body, its bowel too, stays as its remains record.
            equal_amount(
                s.fauna().view().remains.iter().find(|r| r.id == id).expect("its remains").at_death,
                Taken {
                    organic: before.stored_organic(),
                    mineral: before.stored_mineral(),
                    energy: before.stored_energy(),
                },
            );
        } else {
            s.edit(|e| e.remove_animal(id)).unwrap();
            close(&s);
            let l = s.fauna().view().ledger;
            equal_amount(
                Taken {
                    organic: l.removed_organic_out,
                    mineral: l.removed_mineral_out,
                    energy: l.removed_energy_out,
                },
                Taken {
                    organic: before.stored_organic(),
                    mineral: before.stored_mineral(),
                    energy: before.stored_energy(),
                },
            );
        }
    }
}

fn strip(v: &mut Value, keys: &[&str]) {
    match v {
        Value::Map(m) => {
            m.retain(|(k, _)| !k.as_text().is_some_and(|k| keys.contains(&k)));
            for (_, v) in m {
                strip(v, keys);
            }
        }
        Value::Array(a) => {
            for v in a {
                strip(v, keys);
            }
        }
        _ => {}
    }
}

#[test]
fn named_saves_preserve_held_state_and_legacy_load_resumes_voiding() {
    use cubarium_voxel::statecodec::{decode_prefix, encode};
    let mut s = scene(|_| {});
    let id = person(&mut s, 8);
    fill(&mut s, id, false);
    colony::set_job(s.fauna_mut(), id, Job::walk_to(30, Z)).unwrap();
    step(&mut s);
    let a = body(&s, id);
    let urge = colony::urge(s.fauna(), id);
    assert!(urge.unwrap().due_since.is_some());
    let back = saved::decode_fauna(&s.fauna().save()).unwrap();
    let b = back.animals().iter().find(|a| a.id == id).unwrap();
    assert_eq!(
        (b.bowel, b.bowel_since, b.age_ticks),
        (a.bowel, a.bowel_since, a.age_ticks)
    );
    assert_eq!(colony::urge(&back, id), urge);
    assert_eq!(
        back.config().founder(Founder::Colonist).bowel.threshold(b),
        s.fauna()
            .config()
            .founder(Founder::Colonist)
            .bowel
            .threshold(&a)
    );

    // A genuine pre-feature state has no held bowel: put the booked matter back into its gut.
    {
        let mut a = s.fauna_mut().body_mut(id);
        a.gut = a.bowel;
        a.bowel = Taken::default();
    }
    let core = s.fauna().save_core_only();
    let full = s.fauna().save();
    let (mut value, rest): (Value, &[u8]) = decode_prefix(&core).unwrap();
    strip(
        &mut value,
        &["bowel", "bowel_since", "bowel_accidents", "latrine"],
    );
    let mut old = encode(&value);
    old.extend_from_slice(rest);
    let exts: Vec<_> = cubarium_voxel_fauna::read_trailer(&full[core.len()..])
        .unwrap()
        .into_iter()
        .map(|(n, blob)| {
            if n != colony::SAVE_NAME {
                return (n, blob);
            }
            let (mut v, rest): (Value, &[u8]) = decode_prefix(&blob).unwrap();
            strip(&mut v, &["urge"]);
            let mut bytes = encode(&v);
            bytes.extend_from_slice(rest);
            (n, bytes)
        })
        .collect();
    old.extend(cubarium_voxel_fauna::trailer(&exts));
    let (world, flora, fauna) = saved::decode(
        &s.world().save(),
        &cubarium_voxel_flora::snapshot::encode(s.flora()),
        &old,
        &[],
    )
    .unwrap();
    let mut loaded = Sim::new(
        world,
        flora,
        fauna,
        SimConfig {
            threads: 1,
            overlap: false,
            water_every: 1,
        },
        None,
    );
    loaded.set_mode(ScheduleMode::Static);
    assert_eq!(body(&loaded, id).bowel, Taken::default());
    assert_eq!(colony::urge(loaded.fauna(), id), Some(Urge::default()));
    let period = (VOID_S * f64::from(TICK_HZ)) as u64;
    loaded.fauna_mut().body_mut(id).age_ticks = period - 1;
    step(&mut loaded);
    assert_eq!(
        body(&loaded, id).bowel,
        WASTE,
        "legacy colonist must resume holding its gut waste"
    );
}

#[test]
fn away_destination_is_dry_even_when_the_nearest_face_is_wet() {
    let mut s = scene(|c| c.settlement.latrine.away_m = 0.0);
    let id = person(&mut s, 8);
    fill(&mut s, id, false);
    assert!(
        s.world_mut().apply(WorldCommand::AddWater {
            x: 8,
            y: Y + 1,
            z: Z,
            volume_m3: V * V * 0.02,
        }) > 0.0
    );
    assert!(s.world().view().water_depth_m(8, Y, Z) > 0.0);
    step(&mut s);
    let Some(Dest::Away(c)) = job(&s, id).dest else {
        panic!("no away destination: {:?}", job(&s, id));
    };
    assert_ne!(c, [8, Y, Z], "the nearest face was wet");
    assert_eq!(
        s.world().view().water_depth_m(i64::from(c[0]), c[1], c[2]),
        0.0
    );
}

#[test]
fn actual_away_deposit_keeps_clearance_despite_job_reach() {
    let mut s = scene(|c| {
        c.settlement.latrine.away_m = 0.75;
        c.settlement.reach_m = 0.5;
    });
    colony::place_store(s.fauna_mut(), point(8, Z), V, 100.0).unwrap();
    let id = person(&mut s, 8);
    fill(&mut s, id, false);
    let site = until_empty(&mut s, id);
    let dx = (f64::from(site.x) - 8.0).abs();
    let dz = (f64::from(site.z) - f64::from(Z)).abs();
    let distance = (dx.min(f64::from(W) - dx) * V).hypot(dz.min(f64::from(D) - dz) * V);
    assert!(
        distance >= 0.75 - 1e-9,
        "waste landed {distance} m from the store at {site:?}; a legal destination alone is insufficient"
    );
}
