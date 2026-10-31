//! Frozen catch cases from the Stage 1 contract, with explicit prey geometry.
#[path = "predation_fixture.rs"]
#[allow(dead_code)]
mod fixture;
use fixture::*;
use crate::{Activity, Attachment, Diet, Fauna, Food, Founder, HuntMode, Hunter, MobilityMode};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig};

const SP: Founder = Founder::Seedporter;
const BW: Founder = Founder::Bellwing;

fn scene(hunters: usize) -> (World, Flora, Fauna, Vec<u64>, u64) {
    let world = at_hour(12.0, 615);
    let mut c = hunting_config();
    c.hunt.meal_first = true;
    c.hunt.reachable_only = true;
    c.hunt.carcass_scan_m = 3.0;
    c.perception.remote_hz = crate::TICK_HZ as f64;
    let mut prey = [false; Founder::COUNT];
    prey[BW.index()] = true;
    let p = &mut c.founders[SP.index()];
    p.active = Activity::Always;
    p.catch_bellwings = true;
    p.catch_gain_min = 0.0;
    p.catch_ceiling_m = 0.5;
    p.catch_foray_m = 0.0;
    p.diet = Diet::of(&[Food::Fruit, Food::Carrion]);
    p.hunter = Some(Hunter {
        prey, strike_power: 8.0, prey_max_ratio: 4.0,
        strike_reach_length_fraction: 0.8, jaw_band_height_fraction: 2.0,
        vertical_reach_m: 0.0, jaw_forward_length_fraction: 0.5,
        strike_warning_scale: 1.0, windup_s: 0.1, lunge_s: 0.15,
        recovery_s: 0.5, strike_cost_s: 0.1, lure_power: 0.0,
        prey_weight: [1.0; Founder::COUNT], prey_juveniles_only: [false; Founder::COUNT],
        prey_ashore_only: [false; Founder::COUNT], lunge_blocks: false,
    });
    let mut fauna = Fauna::new(c);
    fauna.set_births_enabled(false);
    let ids: Vec<_> = (0..hunters).map(|_| {
        let id = introduce(&mut fauna, &world, SP, HUNTING);
        place(&mut fauna, id, 3.0, LANE_Z, EAST);
        let mut a = fauna.body_mut(id);
        a.pose.y_m = SURFACE_M;
        a.eating = true;
        drop(a);
        drive(&mut fauna, id, 0.0, true);
        id
    }).collect();
    let prey = introduce(&mut fauna, &world, BW, crate::StartingStores::FULL);
    let g = fauna.config.founder(SP).body_at(animal(&fauna, ids[0]).body);
    // Halfway along the forward capsule, safely inside, with equal feet heights.
    place(&mut fauna, prey, 3.0 + 0.9 * g.length_m, LANE_Z, WEST);
    {
        let mut a = fauna.body_mut(prey);
        a.pose.y_m = SURFACE_M;
        a.mobility.mode = MobilityMode::Perched;
        a.mobility.falling = false;
    }
    drive(&mut fauna, prey, 0.0, false);
    (world, Flora::new(FloraConfig::default()), fauna, ids, prey)
}

fn warm(world: &World, flora: &Flora, fauna: &mut Fauna) {
    fauna.core_mut().warm_routes(&world.view(), &[SP]);
    fauna.core_mut().carcass_sites(&flora.view());
}

#[test]
fn maps_catch_frozen_actions_match_hand_cases_and_the_serial_lane() {
    for case in ["in reach", "just outside", "carcass", "attached", "not eating", "climb mode", "wall climb"] {
        let (world, mut flora, mut fauna, ids, prey) = scene(1);
        let id = ids[0];
        match case {
            "just outside" => {
                let a = animal(&fauna, id);
                let b = animal(&fauna, prey);
                let g = fauna.config.founder(SP).body_at(a.body);
                let pg = fauna.config.founder(BW).body_at(b.body);
                // Explicit capsule end plus both body radii, then 1 mm outside it.
                let end = 1.3 * g.length_m + g.footprint_radius() + pg.footprint_radius();
                place(&mut fauna, prey, 3.0 + end + 0.001, LANE_Z, WEST);
                fauna.body_mut(prey).pose.y_m = SURFACE_M;
            }
            "carcass" => {
                let a = animal(&fauna, id);
                let g = fauna.config.founder(SP).body_at(a.body);
                for (x, z) in crate::body::mouth_columns(&world.view(), &a.pose, &g) {
                    let site = crate::Site { x: x as u32, y: a.site.y, z };
                    assert!(flora.deposit(site, Deposit {
                        kind: DepositKind::Carrion, organic: 0.1, mineral: 0.01, energy: 0.2,
                    }));
                    assert!(flora.lay_carcass(site, cubarium_voxel_flora::Carcass {
                        lineage: BW.index() as u8, heading_rad: EAST, organic: 0.1,
                    }));
                }
            }
            "attached" => {
                let mut a = fauna.body_mut(id);
                a.attached = Some(Attachment { host: prey });
                a.hunt.mode = HuntMode::Travel;
                a.hunt.samples = 3;
            }
            "not eating" => fauna.body_mut(id).eating = false,
            "climb mode" => fauna.body_mut(id).mobility.mode = MobilityMode::Climb,
            "wall climb" => {
                let site = animal(&fauna, id).site;
                fauna.body_mut(id).mobility.climb = Some(crate::WallClimb {
                    ascending: true, from: site, to: crate::Site { y: site.y + 1, ..site },
                    dir: (1, 0), progress_m: 0.0, rise_m: VOXEL_M,
                });
            }
            _ => {}
        }
        warm(&world, &flora, &mut fauna);
        let i = fauna.animals().iter().position(|a| a.id == id).unwrap();
        let before = fauna.save();
        let mut lane = fauna.clone();
        let (action, writes) = {
            let mut own = crate::own::Own::frozen(fauna.see(), i);
            let action = crate::hunt::catch_step(&mut own, i, &world.view(), &flora.view());
            assert!(!own.bailed(), "{case}: warm catch bailed");
            (action, own.into_writes().unwrap())
        };
        assert_eq!(fauna.save(), before, "{case}: frozen decision leaked a write");
        let serial = lane.lane(|cx| crate::hunt::catch_step(cx, i, &world.view(), &flora.view()));
        assert_eq!(format!("{action:?}"), format!("{serial:?}"), "{case}");
        match case {
            "in reach" | "carcass" => assert_eq!(action.map(|a| (a.forward, a.turn, a.feed)), Some((0.0, 0.0, 1.0)), "{case}"),
            _ => assert!(action.is_none(), "{case}: should decline catch, got {action:?}"),
        }
        fauna.lane(|cx| crate::own::apply_all(cx, vec![writes]));
        assert_eq!(fauna.save(), lane.save(), "{case}: applied body, side state and claims differ");
        if case == "attached" {
            assert_eq!(animal(&fauna, id).hunt.mode, HuntMode::Travel, "a body-only guard must preserve the existing hunt");
            assert_eq!(animal(&fauna, id).hunt.samples, 3);
        }
        if case == "in reach" { assert_eq!(animal(&fauna, id).hunt.mode, HuntMode::Wait); }
        if case == "carcass" { assert_eq!(animal(&fauna, id).hunt.mode, HuntMode::Meal); }
    }
}

#[test]
fn maps_catch_two_hunters_claim_the_same_prey_in_body_order_without_leaks() {
    let (world, flora, mut fauna, ids, _) = scene(2);
    warm(&world, &flora, &mut fauna);
    let before = fauna.save();
    let mut lane = fauna.clone();
    let mut writes = Vec::new();
    for id in ids {
        let i = fauna.animals().iter().position(|a| a.id == id).unwrap();
        let mut own = crate::own::Own::frozen(fauna.see(), i);
        let action = crate::hunt::catch_step(&mut own, i, &world.view(), &flora.view());
        assert_eq!(action.map(|a| a.feed), Some(1.0));
        writes.push(own.into_writes().expect("neither catch bails"));
        let serial = lane.lane(|cx| crate::hunt::catch_step(cx, i, &world.view(), &flora.view()));
        assert_eq!(format!("{action:?}"), format!("{serial:?}"));
    }
    assert_eq!(fauna.save(), before, "two simultaneous decisions leave shared state untouched");
    fauna.lane(|cx| crate::own::apply_all(cx, writes));
    assert_eq!(fauna.save(), lane.save(), "claims resolve like the lane, exactly once each");
    assert_eq!(fauna.ledger.funnel[SP.index()][BW.index()][crate::perception::APPROACHED], 2);
}

#[test]
fn maps_catch_a_sensed_foray_matches_the_lane_on_a_warm_route() {
    let (world, flora, mut fauna, ids, prey) = scene(1);
    let id = ids[0];
    place(&mut fauna, prey, 5.5, LANE_Z, WEST);
    fauna.body_mut(prey).pose.y_m = SURFACE_M;
    {
        let p = &mut fauna.config_mut().founders[SP.index()];
        p.catch_foray_m = 4.0;
        p.catch_foray_min = 1.0;
        p.catch_foray_s = 2.0;
    }
    let b = animal(&fauna, prey);
    fauna.lane(|cx| {
        let p = cx.side.percepts.entry(id).or_default();
        p.n = 1;
        p.tracks[0] = crate::Track {
            known: true, id: prey, lineage: BW.index() as u8,
            class: crate::perception::class::PREY, modes: crate::perception::SIGHT,
            x: b.pose.x, z: b.pose.z, y_m: b.pose.y_m, tick: 0,
            ..Default::default()
        };
    });
    warm(&world, &flora, &mut fauna);
    let before = fauna.save();
    let mut lane = fauna.clone();
    let (action, writes) = {
        let mut own = crate::own::Own::frozen(fauna.see(), 0);
        let action = crate::hunt::catch_step(&mut own, 0, &world.view(), &flora.view());
        (action, own.into_writes().expect("a warm foray must not bail"))
    };
    let a = action.expect("sensed reachable prey should draw a foray");
    assert_eq!((a.forward, a.feed), (1.0, 0.0));
    assert_eq!(fauna.save(), before);
    let serial = lane.lane(|cx| crate::hunt::catch_step(cx, 0, &world.view(), &flora.view()));
    assert_eq!(format!("{action:?}"), format!("{serial:?}"));
    fauna.lane(|cx| crate::own::apply_all(cx, vec![writes]));
    assert_eq!(animal(&fauna, id).hunt.mode, HuntMode::Travel);
    assert_eq!(fauna.save(), lane.save());
}

#[test]
fn maps_catch_route_field_statistics_are_claimed_once_per_hunter() {
    use crate::own::Rules;
    let (world, flora, mut fauna, ids, _) = scene(2);
    warm(&world, &flora, &mut fauna);
    let graph = fauna.lane(|cx| Rules::routes(cx, &world.view(), SP));
    assert!(!graph.faces.is_empty(), "fixture needs walkable nodes");
    let goal = graph.faces.len() / 2;
    let before = fauna.route_stats.hunt_fields;
    let snapshot = fauna.save();
    let mut writes = Vec::new();
    for &id in &ids {
        let i = fauna.animals().iter().position(|a| a.id == id).unwrap();
        let mut own = crate::own::Own::frozen(fauna.see(), i);
        let field = Rules::hunt_path(&mut own, &graph, id, goal, 20);
        assert_eq!(field.get(&goal), Some(&0));
        writes.push(own.into_writes().unwrap());
    }
    assert_eq!(fauna.save(), snapshot, "route side state leaked");
    assert_eq!(fauna.route_stats.hunt_fields, before, "statistics leaked outside claims");
    fauna.lane(|cx| crate::own::apply_all(cx, writes));
    assert_eq!(fauna.route_stats.hunt_fields.builds, before.builds + 2);
    assert_eq!(fauna.route_stats.hunt_fields.old_builds, before.old_builds + 2);
    // Each hunter now reuses its own field, and contributes exactly one hit claim.
    let mut writes = Vec::new();
    for &id in &ids {
        let i = fauna.animals().iter().position(|a| a.id == id).unwrap();
        let mut own = crate::own::Own::frozen(fauna.see(), i);
        Rules::hunt_path(&mut own, &graph, id, goal, 20);
        writes.push(own.into_writes().unwrap());
    }
    fauna.lane(|cx| crate::own::apply_all(cx, writes));
    assert_eq!(fauna.route_stats.hunt_fields.builds, before.builds + 2);
    assert_eq!(fauna.route_stats.hunt_fields.same, before.same + 2);
}

// Run this case alone with --features profile: the counters are process-global.
#[cfg(feature = "profile")]
#[test]
fn maps_catch_due_hungry_seedporter_has_zero_serial_bails_in_a_real_tick() {
    use cubarium_voxel::profile::rules::{read, Rule};
    let (world, mut flora, mut fauna, ids, _) = scene(1);
    let teachers = fauna.config.teachers;
    fauna.controllers.set(ids[0], crate::controller::heuristic(SP, teachers));
    let cap = fauna.config.founder(SP).core.reserve_cap;
    let mut a = fauna.body_mut(ids[0]);
    a.reserve = 0.1 * cap * a.body;
    a.eating = true;
    drop(a);
    let before_catch = read(Rule::Catch)[1];
    let before_serial = read(Rule::Serial)[1];
    for _ in 0..20 {
        fauna.step_with(&world, &mut flora, 1);
        if read(Rule::Catch)[1] > before_catch { break; }
    }
    assert!(read(Rule::Catch)[1] > before_catch, "fixture never ran a due catch");
    assert_eq!(read(Rule::Serial)[1], before_serial, "a hungry due seedporter still bailed");
}
