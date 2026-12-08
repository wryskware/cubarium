//! Independent LS-NURSE cases, derived from the owner's nursing requirement.
//! All nursing numbers below are fixture inputs, not assertions about preset tuning.

use super::fixture::{
    EAST, LANE_Z, SURFACE_M, VOXEL_M, WEST, animal, animal_mut, assert_closes, drive, introduce,
    place,
};
use crate::{
    Actions, Activity, Command, Fauna, FaunaConfig, Founder, Herding, MobilityMode, Nursing,
    PerchAnchor, Pose, SenseTable, StartingStores, Steer,
};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species as Plant};

const LS: Founder = Founder::Loftstrider;

fn nursing() -> Nursing {
    Nursing {
        weaning_age_s: 1000.0,
        nurse_radius_m: 0.6,
        nurse_rate_per_s: 0.001,
        nurse_reserve_floor: 0.25,
        nurse_efficiency: 0.6,
        follow_m: 0.8,
        follow_pull: 1.0,
        leash_m: 3.0,
        mother_memory_s: 2.0,
    }
}

fn config(founder: Founder, edit: impl FnOnce(&mut Nursing)) -> FaunaConfig {
    let mut c = crate::rhythm::fixed_config();
    c.perception.remote_hz = f64::from(crate::TICK_HZ);
    for p in &mut c.founders {
        p.active = Activity::Always;
        p.nursing = Nursing::default();
        p.herding = Herding::default();
        p.young = Default::default();
        p.defence = Default::default();
        p.calls = Default::default();
        p.rest = Default::default();
        p.catch_bellwings = false;
        p.core.maintenance_per_s = 0.0;
        p.core.growth_max_per_s = 0.0;
        p.core.lifespan_median_s = 0.0;
        p.motor_respiration_per_s = 0.0;
    }
    let p = &mut c.founders[founder.index()];
    p.senses = SenseTable {
        live: true,
        sight_m: 16.0,
        sight_night_m: 16.0,
        sight_still_fraction: 1.0,
        sight_half_angle_deg: 180.0,
        kin_tracks: 8,
        ..SenseTable::default()
    };
    p.nursing = nursing();
    edit(&mut p.nursing);
    if founder == LS {
        // A tall walking mother and a calf one third of her linear dimensions.
        p.core.body_max = 27.0;
        p.core.body_min = 1.0;
        p.core.birth_body = 20.0;
        p.core.birth_cost = 2.0;
        p.core.reserve_cap = 0.5;
        p.adult_length_m = 1.2;
        p.adult_width_m = 0.4;
        p.adult_height_m = 3.0;
        p.cruise_body_lengths_per_s = 2.0;
        p.yaw_cap_rad_per_s = 4.0;
        p.glider = None;
        p.flight = None;
        p.climbs_walls = false;
    }
    c
}

fn body(f: &mut Fauna, w: &World, founder: Founder, x: f64, fraction: f64, fill: f64) -> u64 {
    let id = introduce(
        f,
        w,
        founder,
        StartingStores {
            body: fraction,
            reserve: fill,
        },
    );
    put(f, id, x, EAST);
    drive(f, id, 0.0, false);
    id
}

fn put(f: &mut Fauna, id: u64, x: f64, heading: f64) {
    place(f, id, x, LANE_Z, heading);
    animal_mut(f, id).pose.y_m = SURFACE_M;
}

fn calf(f: &mut Fauna, w: &World, founder: Founder, x: f64, mother: Option<u64>, fill: f64) -> u64 {
    let core = f.config.founder(founder).core;
    let id = body(f, w, founder, x, core.body_min / core.body_max, fill);
    {
        let mut a = animal_mut(f, id);
        a.mother = mother;
        a.age_ticks = u64::from(crate::TICK_HZ);
    }
    let teachers = f.config.teachers;
    f.controllers.set(id, crate::heuristic(founder, teachers));
    id
}

fn scene(edit: impl FnOnce(&mut Nursing), gap: f64, fill: f64) -> (World, Flora, Fauna, u64, u64) {
    let w = super::world(false);
    let flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config(LS, edit));
    f.set_births_enabled(false);
    let m = body(&mut f, &w, LS, 7.0, 1.0, 0.9);
    let y = calf(&mut f, &w, LS, 7.0 - gap, Some(m), fill);
    (w, flora, f, m, y)
}

fn steps(f: &mut Fauna, w: &World, flora: &mut Flora, ticks: u32) {
    for _ in 0..ticks {
        f.step_with(w, flora, 1);
    }
}

fn distance(f: &Fauna, w: &World, m: u64, y: u64) -> f64 {
    let (a, b) = (animal(f, m).pose, animal(f, y).pose);
    let (dx, dz) = w.config().wrap_m().delta((a.x, a.z), (b.x, b.z));
    dx.hypot(dz).hypot(a.y_m - b.y_m)
}

fn received(f: &Fauna, founder: Founder) -> f64 {
    f.ledger.nursed_received_by_founder[founder.index()]
}

fn nurse(f: &mut Fauna, w: &World) {
    f.in_stage(|c, b| crate::nurse::nurse(c, b, &w.view(), 1));
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-11 * expected.abs().max(1.0),
        "{actual} != {expected}"
    );
}

#[test]
fn hungry_ground_calf_overrides_browse_and_opposing_herd_then_holds_for_milk() {
    let (w, mut flora, mut f, m, y) = scene(|_| {}, 3.0, 0.1);
    f.config_mut().founders[LS.index()].herding = Herding {
        comfort_m: 0.5,
        pull: 1.0,
        herd_max: 0,
        memory_s: 0.0,
        young_only: false,
        follow_moving: false,
    };
    body(&mut f, &w, LS, 1.5, 1.0, 0.9);
    body(&mut f, &w, LS, 2.0, 1.0, 0.9);
    let wood = flora.config().species(Plant::Lanternberry).wood_max;
    assert!(flora.apply(
        &w,
        FloraCommand::Seed {
            x: 12,
            z: 6,
            species: Plant::Lanternberry,
            wood
        }
    ));
    put(&mut f, y, 4.0, WEST);
    let start = distance(&f, &w, m, y);
    let mut directed = false;
    for _ in 0..180 {
        f.step_with(&w, &mut flora, 1);
        let a = animal(&f, y);
        assert_eq!(
            a.mobility.mode,
            MobilityMode::Ground,
            "a ground calf must walk"
        );
        assert!(a.mobility.climb.is_none() && a.mobility.perch.is_none());
        directed |= f.steer_of(y) == Some(Steer::Nurse);
        if received(&f, LS) > 0.0 {
            break;
        }
    }
    assert!(
        directed,
        "mother must override the westward browse and herd"
    );
    let gap = distance(&f, &w, m, y);
    assert!(
        gap < start && gap <= f.config.founder(LS).nursing.nurse_radius_m,
        "calf must reach 3D nursing contact: start {start}, end {gap}"
    );
    assert!(
        received(&f, LS) > 0.0,
        "reaching a tall mother must actually yield milk"
    );
    // Contact can occur between controller decisions. Give it a decision to
    // replace the held approach with a hold, then check that hold's effect.
    for _ in 0..crate::TICK_HZ {
        if f.steer_of(y) == Some(Steer::Nurse) && animal(&f, y).founder_state.held.forward == 0.0 {
            break;
        }
        f.step_with(&w, &mut flora, 1);
    }
    assert_eq!(f.steer_of(y), Some(Steer::Nurse));
    close(animal(&f, y).founder_state.held.forward, 0.0);
    let at_contact = animal(&f, y).pose;
    let milk = received(&f, LS);
    steps(&mut f, &w, &mut flora, 8);
    assert_eq!(
        animal(&f, y).pose,
        at_contact,
        "a still hungry calf holds beside her"
    );
    assert!(received(&f, LS) > milk);
    assert_closes(&f, "walking to a tall nursing mother");
}

#[test]
fn sated_ground_calf_forages_inside_leash_and_returns_outside_it() {
    for (gap, returning) in [(1.5, false), (4.0, true)] {
        let (w, mut flora, mut f, m, y) = scene(|n| n.follow_m = 0.0, gap, 1.0);
        let start = distance(&f, &w, m, y);
        let mut nursing_goal = false;
        for _ in 0..12 {
            f.step_with(&w, &mut flora, 1);
            nursing_goal |= f.steer_of(y) == Some(Steer::Nurse);
        }
        assert_eq!(nursing_goal, returning, "sated calf at {gap} m, leash 3 m");
        if returning {
            assert!(
                distance(&f, &w, m, y) < start,
                "outside the leash it walks back"
            );
        } else {
            assert_ne!(
                animal(&f, y).pose.x,
                7.0 - gap,
                "inside the leash its own search can walk"
            );
        }
        close(received(&f, LS), 0.0);
    }
}

#[test]
fn sated_ground_calf_beyond_follow_distance_keeps_the_maternal_drift() {
    // With the leash off, main's drift path still turns toward her beyond follow_m.
    let (w, _, mut f, _, y) = scene(|n| n.leash_m = 0.0, 2.0, 1.0);
    put(&mut f, y, 5.0, 0.0);
    animal_mut(&mut f, y).state = crate::State::Walking;
    f.tick += 1;
    crate::perception::sense_pass_on(&mut f, &w.view(), false, 1.0, 1);
    let i = f.animals().iter().position(|a| a.id == y).unwrap();
    let walking = Actions {
        forward: 1.0,
        turn: 0.0,
        feed: 0.0,
    };
    let toward = f
        .lane(|cx| crate::herding::steer(cx, i, walking, crate::Seek::Search, w.config().wrap_m()))
        .expect("a sensed mother beyond follow_m pulls her calf");
    assert!(
        toward.turn > 0.0,
        "the mother is east of its northward heading: {toward:?}"
    );
    f.config_mut().founders[LS.index()].nursing.follow_m = 0.0;
    assert!(
        f.lane(|cx| crate::herding::steer(
            cx,
            i,
            walking,
            crate::Seek::Search,
            w.config().wrap_m()
        ))
        .is_none()
    );
}

#[test]
fn ground_calf_tracks_last_sensed_mother_only_until_memory_expires() {
    let (w, mut flora, mut f, m, y) = scene(|_| {}, 3.0, 0.1);
    let cadence = f.config.manifest(LS).cadence_ticks().max(1) as u32;
    let stale = 2 * f.config.perception.stagger_ticks() as u32 + 1;
    let wait = cadence + stale;
    let memory_ticks = 3 * wait;
    f.config_mut().founders[LS.index()].nursing.mother_memory_s =
        f64::from(memory_ticks) * crate::DT;
    // Slow enough that it cannot reach the remembered place before expiry.
    f.config_mut().founders[LS.index()].cruise_body_lengths_per_s = 0.25;
    for _ in 0..crate::TICK_HZ {
        if f.side().mother_seen.contains_key(&y) {
            break;
        }
        f.step_with(&w, &mut flora, 1);
    }
    let remembered = *f
        .side()
        .mother_seen
        .get(&y)
        .expect("mother sensed before losing her");
    let start_x = animal(&f, y).pose.x;
    f.config_mut().founders[LS.index()].senses = SenseTable {
        live: true,
        ..SenseTable::default()
    };
    put(&mut f, m, 1.0, EAST);
    // At least one decision after sensory freshness, still within memory.
    steps(&mut f, &w, &mut flora, wait);
    assert_eq!(
        f.steer_of(y),
        Some(Steer::Nurse),
        "memory must outlast sensory freshness"
    );
    assert!(
        animal(&f, y).pose.x > start_x,
        "walk east to remembered mother, not west to her unseen new position"
    );
    assert_eq!(f.side().mother_seen.get(&y).unwrap().x, remembered.x);
    assert!(
        distance(&f, &w, m, y) > f.config.founder(LS).nursing.nurse_radius_m,
        "fixture: the unseen mother is outside touch range"
    );
    steps(&mut f, &w, &mut flora, memory_ticks + cadence);
    assert_ne!(
        f.steer_of(y),
        Some(Steer::Nurse),
        "the expired memory cannot keep driving it"
    );
    assert!(!f.side().mother_seen.contains_key(&y));
    let here = animal(&f, y).pose;
    let (dx, dz) = w
        .config()
        .wrap_m()
        .delta((here.x, here.z), (remembered.x, remembered.z));
    assert!(
        dx.hypot(dz) > f.config.founder(LS).nursing.nurse_radius_m,
        "memory must expire before the calf reaches the remembered place"
    );
}

#[test]
fn ground_milk_obeys_body_scaled_rate_efficiency_and_conservation() {
    let (w, _, mut f, m, y) = scene(|n| n.nurse_rate_per_s = 0.02, 0.2, 0.1);
    let n = f.config.founder(LS).nursing;
    let (before_m, before_y) = (animal(&f, m), animal(&f, y));
    let expected = n.nurse_rate_per_s * before_m.body * crate::DT * 3.0;
    for _ in 0..3 {
        nurse(&mut f, &w);
    }
    let (after_m, after_y) = (animal(&f, m), animal(&f, y));
    close(before_m.reserve - after_m.reserve, expected);
    close(
        after_y.reserve - before_y.reserve,
        n.nurse_efficiency * expected,
    );
    close(f.ledger.nursed_given_by_founder[LS.index()], expected);
    close(received(&f, LS), n.nurse_efficiency * expected);
    close(f.ledger.respired_out, (1.0 - n.nurse_efficiency) * expected);
    assert_closes(&f, "three bounded milk transfers");
}

#[test]
fn ground_mother_never_pays_milk_from_below_her_reserve_floor() {
    for offset in [-0.01, 0.0, 0.001] {
        let w = super::world(false);
        let mut f = Fauna::new(config(LS, |n| n.nurse_rate_per_s = 1.0));
        f.set_births_enabled(false);
        let n = f.config.founder(LS).nursing;
        let mother = body(&mut f, &w, LS, 7.0, 1.0, n.nurse_reserve_floor + offset);
        calf(&mut f, &w, LS, 6.8, Some(mother), 0.1);
        let before = animal(&f, mother);
        let floor = f.config.founder(LS).core.reserve_of(before.body) * n.nurse_reserve_floor;
        nurse(&mut f, &w);
        nurse(&mut f, &w);
        close(animal(&f, mother).reserve, before.reserve.min(floor));
        close(
            received(&f, LS),
            (before.reserve - floor).max(0.0) * n.nurse_efficiency,
        );
        assert_closes(&f, "milk limited by maternal floor");
    }
}

#[test]
fn ground_milk_contact_is_three_dimensional_and_includes_the_radius_boundary() {
    // A 3-4-5 triangle in binary-exact eighths: no decimal rounding at contact.
    for (height, eligible) in [(0.5, true), (0.515625, false), (0.875, false)] {
        let (w, _, mut f, m, y) = scene(|n| n.nurse_radius_m = 0.625, 0.375, 0.1);
        animal_mut(&mut f, y).pose.y_m = SURFACE_M + height;
        nurse(&mut f, &w);
        assert_eq!(
            received(&f, LS) > 0.0,
            eligible,
            "horizontal distance .375, vertical {height}: 3D gap {}",
            distance(&f, &w, m, y)
        );
        assert_closes(&f, "3D contact gate");
    }
}

#[test]
fn ground_milk_stops_at_the_exact_weaning_tick() {
    for relative_tick in [-1_i64, 0, 1] {
        let (w, _, mut f, _, y) = scene(|n| n.weaning_age_s = 2.0, 0.2, 0.1);
        let cutoff = (f.config.founder(LS).nursing.weaning_age_s / crate::DT).round() as i64;
        animal_mut(&mut f, y).age_ticks = (cutoff + relative_tick) as u64;
        nurse(&mut f, &w);
        assert_eq!(
            received(&f, LS) > 0.0,
            relative_tick < 0,
            "weaning is exclusive, age = cutoff {relative_tick:+} ticks"
        );
        assert_closes(&f, "weaning boundary");
    }
}

fn independent_scene(
    founder: Founder,
    nursing_off: bool,
    linked: bool,
    adult: bool,
    weaned: bool,
) -> (Fauna, u64) {
    let w = if founder == Founder::Colony {
        super::fixture::plain_of_height(
            cubarium_voxel::weather::DayClock {
                mode: cubarium_voxel::weather::DayMode::Off,
                ..Default::default()
            },
            71,
            64,
        )
    } else {
        super::world(false)
    };
    let mut flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config(founder, |n| {
        if nursing_off {
            *n = Nursing::default();
        }
    }));
    f.set_births_enabled(false);
    if founder == Founder::Colony {
        // This sessile lineage has a native anchored introduction, not a walker.
        let wood = flora.config().species(Plant::Vaulttree).wood_max;
        for x in [8, 28] {
            assert!(flora.apply(
                &w,
                FloraCommand::Seed {
                    x,
                    z: 6,
                    species: Plant::Vaulttree,
                    wood,
                }
            ));
        }
        let hosts: Vec<_> = flora
            .view()
            .stands
            .iter()
            .map(|s| crate::larva::LarvaHost::Stand(s.id))
            .collect();
        let start = crate::colony::ColonyStart {
            workers: f.config.colony.world_found_workers,
            pool_workers: 0.0,
        };
        let m = f
            .introduce_colony(&w, &flora, hosts[0], start)
            .expect("first anchored colony");
        let y = f
            .introduce_colony(&w, &flora, hosts[1], start)
            .expect("second anchored colony");
        animal_mut(&mut f, y).mother = linked.then_some(m);
        steps(&mut f, &w, &mut flora, 8);
        return (f, y);
    }
    let m = body(&mut f, &w, founder, 7.0, 1.0, 0.9);
    let y = if adult {
        let y = body(&mut f, &w, founder, 4.0, 1.0, 0.1);
        let teachers = f.config.teachers;
        f.controllers.set(y, crate::heuristic(founder, teachers));
        y
    } else {
        calf(&mut f, &w, founder, 4.0, None, 0.1)
    };
    {
        let mut a = animal_mut(&mut f, y);
        a.mother = linked.then_some(m);
        if weaned || adult {
            a.age_ticks = (nursing().weaning_age_s / crate::DT).ceil() as u64;
        }
    }
    steps(&mut f, &w, &mut flora, 8);
    (f, y)
}

#[test]
fn weaned_ground_young_and_adults_keep_their_independent_behaviour() {
    for adult in [false, true] {
        let (linked, y) = independent_scene(LS, false, true, adult, true);
        let (unlinked, other_y) = independent_scene(LS, false, false, adult, true);
        let mut a = animal(&linked, y);
        a.mother = None;
        assert_eq!(a, animal(&unlinked, other_y), "weaned body, adult={adult}");
        assert_ne!(linked.steer_of(y), Some(Steer::Nurse));
        close(received(&linked, LS), 0.0);
    }
    let (orphan, y) = independent_scene(LS, false, false, false, false);
    assert_ne!(
        orphan.steer_of(y),
        Some(Steer::Nurse),
        "a dependent-age orphan has no maternal goal"
    );
}

#[test]
fn nursing_off_leaves_every_lineage_independent_of_a_maternal_link() {
    // Main: non-gliders never enter the mother-goal block; gliders get no goal
    // from a nursing-off table. Both use their normal controller afterward.
    for founder in Founder::ALL {
        // BONDS stage 1: a pack lineage's young is dependent by its mother link (it reads its
        // mother's den and bonds), so its behaviour follows the link by design.
        if crate::FaunaConfig::default().founder(founder).pack.is_some() {
            continue;
        }
        // RS-SEAMS: a counted lineage (the rimling) has no bodies, so no young and no link.
        if crate::FaunaConfig::default().founder(founder).counted() {
            continue;
        }
        let (linked, y) = independent_scene(founder, true, true, false, false);
        let (unlinked, other_y) = independent_scene(founder, true, false, false, false);
        let mut a = animal(&linked, y);
        a.mother = None;
        assert_eq!(
            a,
            animal(&unlinked, other_y),
            "nursing-off lineage index {}",
            founder.index()
        );
        assert_ne!(linked.steer_of(y), Some(Steer::Nurse));
        close(received(&linked, founder), 0.0);
    }
}

#[test]
fn ground_calf_flees_even_when_its_mother_is_toward_the_threat() {
    for threatened in [false, true] {
        let (w, mut flora, mut f, _, y) = scene(|_| {}, 3.0, 0.1);
        {
            let c = f.config_mut();
            c.founders[LS.index()].vigilance = crate::Vigilance::default();
            c.predation.flee_sight_m = 4.0;
            let h = c.founders[Founder::Lanternjaw.index()]
                .hunter
                .as_mut()
                .expect("a hunter");
            h.prey[LS.index()] = true;
            h.prey_weight[LS.index()] = 1.0;
            h.prey_juveniles_only[LS.index()] = false;
            h.prey_ashore_only[LS.index()] = false;
        }
        if threatened {
            let predator = body(&mut f, &w, Founder::Lanternjaw, 5.2, 1.0, 0.9);
            put(&mut f, predator, 5.2, WEST);
            assert!(
                crate::perception::threat_to(&f.config, &animal(&f, y), &animal(&f, predator)),
                "fixture: this hunter actually hunts the calf's lineage"
            );
        }
        steps(&mut f, &w, &mut flora, 8);
        let expected = if threatened {
            Steer::Flee
        } else {
            Steer::Nurse
        };
        assert_eq!(f.steer_of(y), Some(expected), "threatened={threatened}");
    }
}

#[test]
fn seedporter_still_climbs_to_mother_in_a_stand_and_receives_milk() {
    // Main's to_mother ground arm chooses her climbable stand when lift > half
    // a voxel; the other mobility arms retain their climb/perch/glide actions.
    let founder = Founder::Seedporter;
    let w = super::world(false);
    let mut flora = Flora::new(FloraConfig::default());
    let wood = flora.config().species(Plant::Lanternberry).wood_max;
    assert!(flora.apply(
        &w,
        FloraCommand::Seed {
            x: 24,
            z: 6,
            species: Plant::Lanternberry,
            wood
        }
    ));
    let site = flora.view().stands[0].site;
    let top = flora
        .view()
        .layers_at(site)
        .filter(|l| l.foliage_index.is_some())
        .map(|l| l.cell)
        .max()
        .expect("crown") as f64
        * VOXEL_M
        + VOXEL_M;
    let mut c = config(founder, |_| {});
    let p = &mut c.founders[founder.index()];
    p.cruise_body_lengths_per_s = 6.0;
    p.climb_speed_fraction = 1.0;
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    let x = (f64::from(site.x) + 0.5) * VOXEL_M;
    let z = (f64::from(site.z) + 0.5) * VOXEL_M;
    assert!(f.apply(
        &w,
        Command::IntroduceAloft {
            pose: Pose {
                x,
                z,
                y_m: top,
                heading_rad: EAST
            },
            founder,
            stores: StartingStores {
                body: 1.0,
                reserve: 0.9
            },
        }
    ));
    let m = f.animals().last().unwrap().id;
    drive(&mut f, m, 0.0, false);
    steps(&mut f, &w, &mut flora, 1);
    let y = calf(&mut f, &w, founder, x - 0.7, Some(m), 0.1);
    let mut climbed = false;
    for _ in 0..240 {
        f.step_with(&w, &mut flora, 1);
        climbed |= animal(&f, y).mobility.mode == MobilityMode::Climb;
        if received(&f, founder) > 0.0 {
            break;
        }
    }
    assert!(
        climbed,
        "seedporter must retain its climb, rather than walking under her"
    );
    assert!(received(&f, founder) > 0.0, "must reach milk up the stand");
    assert!(matches!(animal(&f, y).mobility.perch.map(|p| p.anchor),
        Some(PerchAnchor::Stand { site: s, .. }) if s == site));
    assert_closes(&f, "seedporter nursing up a stand");
}

#[test]
fn seedporter_in_glide_keeps_airborne_maternal_steering() {
    let founder = Founder::Seedporter;
    let w = super::world(false);
    let mut flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config(founder, |_| {}));
    f.set_births_enabled(false);
    let m = body(&mut f, &w, founder, 7.0, 1.0, 0.9);
    let y = calf(&mut f, &w, founder, 4.0, Some(m), 0.1);
    {
        let mut a = animal_mut(&mut f, y);
        a.pose.heading_rad = 0.0;
        a.pose.y_m = SURFACE_M + 2.0;
        a.mobility.mode = MobilityMode::Glide;
    }
    steps(&mut f, &w, &mut flora, 8);
    assert_eq!(f.steer_of(y), Some(Steer::Nurse));
    let go = animal(&f, y).founder_state.held;
    close(go.forward, 1.0);
    assert!(go.turn > 0.0, "turn east from north toward mother: {go:?}");
    assert_eq!(animal(&f, y).mobility.mode, MobilityMode::Glide);
}
