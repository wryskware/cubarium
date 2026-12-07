//! **SP-OSC's laws** (2026-10-14; written before the fix, from the seed-8 probe of the
//! check-aim loop: a hungry seedporter on the ground held still by its catch's wait for a
//! bellwing perched over its own back, while its tree check, under whose label the wait ran,
//! read the stillness as a stalled walk and traded its aim for the next host every
//! `teachers.press_replan_s`):
//!
//! - **a check aim is kept** until the body arrives, gives the walk up, or finds food: it does
//!   not trade aims while nothing changes;
//! - **the catch waits only for a prey its strike can meet**: a bellwing perched in the strike
//!   band but nearer the body's centre than its jaw's capsule reaches back (over its back,
//!   under its belly) is no catch to wait for; no turn in place brings it into the capsule.
//!
//! Fixtures are hand-built at the 0.25 m reference voxel as in `sp_meal_tests`: soil at
//! `y = 1..=2`, the day clock off. Every bound comes from the config or is a test horizon; no
//! shipped number, ratio or world hash is asserted.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species as Plant};

use crate::{Command, Fauna, FaunaConfig, Founder, HuntMode, MobilityMode, Pose, StartingStores};

const V: f64 = 0.25;
const BW: Founder = Founder::Bellwing;
const SP: Founder = Founder::Seedporter;
const EAST: f64 = std::f64::consts::FRAC_PI_2;
/// The top of the soil, metres.
const SURFACE_M: f64 = 3.0 * V;

fn world() -> World {
    let mut w = World::empty(VoxelConfig {
        width: 48,
        height: 64,
        depth: 16,
        voxel_m: V,
        seed: 7,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    let c = w.config().clone();
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            for y in 1..=2 {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// No nuts on any vaulttree: a crowned one is a check host for its larvae alone.
fn flora_config() -> FloraConfig {
    let mut c = FloraConfig::default();
    c.vaulttree.fruit_per_s = 0.0;
    c.vaulttree.fruit_cap = 0.0;
    c
}

/// Every lineage awake, no ground response, no troop pull; the seedporter catches bellwings,
/// any perched one under a ceiling well above the scene being prey at rest.
fn config() -> FaunaConfig {
    let mut c = crate::larva::insect_config();
    for p in &mut c.founders {
        p.active = crate::Activity::Always;
        p.vigilance = crate::Vigilance::default();
        p.herding = crate::Herding::default();
    }
    let sp = &mut c.founders[SP.index()];
    sp.catch_bellwings = true;
    sp.catch_ceiling_m = 10.0;
    sp.catch_gain_min = 0.0;
    c
}

fn animal(fauna: &Fauna, id: u64) -> crate::Animal {
    *fauna.view().animal(id).expect("alive")
}

fn animal_mut(fauna: &mut Fauna, id: u64) -> crate::BodyMut<'_> {
    fauna.body_mut(id)
}

/// A hungry seedporter on its own heuristic at column `(x, z)`, facing east.
fn seedporter(fauna: &mut Fauna, world: &World, x: i64, z: u32) -> u64 {
    assert!(fauna.apply(world, Command::IntroduceFounder { x, z, founder: SP, stores: StartingStores { body: 1.0, reserve: 0.3 }, heading_rad: EAST }));
    let id = fauna.animals().last().expect("introduced").id;
    let teachers = fauna.config.teachers;
    fauna.controllers.set(id, crate::heuristic(SP, teachers));
    animal_mut(fauna, id).eating = true;
    id
}

/// A bellwing introduced aloft, its controller still.
fn bellwing(fauna: &mut Fauna, world: &World, x: f64, z: f64, y_m: f64) -> u64 {
    assert!(fauna.apply(world, Command::IntroduceAloft { pose: Pose { x, z, heading_rad: -EAST, y_m }, founder: BW, stores: StartingStores::FULL }));
    let id = fauna.animals().last().expect("introduced").id;
    assert!(fauna.set_controller(id, Box::new(crate::Scripted::new(vec![crate::Actions { forward: 0.0, turn: 0.0, feed: 0.0 }]))));
    id
}

/// The height over the seedporter's support at which a perched bellwing's body sits inside
/// the seedporter's strike band (half the band up).
fn in_band_lift(fauna: &Fauna, sp: u64) -> f64 {
    let a = animal(fauna, sp);
    let g = crate::body_of(&fauna.config, &a).expect("a body");
    let h = fauna.config.founder(SP).hunter.expect("the seedporter's catch");
    0.5 * h.strike_height_m(&g)
}

/// Keep bellwing `bw` perched over seedporter `sp`'s centre at `lift` above its support, while
/// the seedporter stands on the ground: inside its strike band, nearer its centre than its
/// jaw's capsule reaches back.
fn hold_over_its_back(fauna: &mut Fauna, sp: u64, bw: u64, lift: f64) {
    let p = animal(fauna, sp);
    if p.mobility.mode != MobilityMode::Ground {
        return;
    }
    let mut b = animal_mut(fauna, bw);
    b.pose.x = p.pose.x;
    b.pose.z = p.pose.z;
    b.pose.y_m = SURFACE_M + lift;
    b.site = p.site;
    b.mobility.mode = MobilityMode::Perched;
    b.mobility.falling = false;
}

/// Fixture checks shared by both laws: the bellwing is the seedporter's prey, and nearer its
/// centre than its strike capsule reaches back from the jaw.
fn assert_over_its_back(fauna: &Fauna, sp: u64, bw: u64) {
    let a = animal(fauna, sp);
    let b = animal(fauna, bw);
    assert!(crate::is_prey_of(&fauna.config, &a, &b), "fixture: the bellwing is its prey");
    let g = crate::body_of(&fauna.config, &a).expect("a body");
    let pg = crate::body_of(&fauna.config, &b).expect("a body");
    let h = fauna.config.founder(SP).hunter.expect("the seedporter's catch");
    let back = h.jaw_forward_length_fraction * g.length_m - g.footprint_radius() - pg.footprint_radius();
    assert!(back > 0.0, "fixture: the capsule starts ahead of the centre by more than both radii ({back} m)");
}

/// **A seedporter with a check aim keeps it until it arrives, gives the walk up, or finds
/// food.** Hungry on the ground with no food in sight and three crowned vaulttrees in the
/// check's reach (larva hosts, holding none), and a bellwing perched over its back that its
/// strike cannot meet: from its first aim on, over ten `teachers.press_replan_s`, no check walk
/// replaces an aim not reached. (The probe: the catch's wait held it still under the check's
/// label, the stillness read as a pressed walk, and every 3 s the walk's host was shunned and
/// the next taken: 20 switches a minute for ten minutes.)
#[test]
fn a_seedporter_with_a_check_aim_keeps_it_until_it_arrives_gives_up_or_finds_food() {
    let world = world();
    let mut flora = Flora::new(flora_config());
    let wood = flora.config().species(Plant::Vaulttree).wood_max;
    for (x, z) in [(26, 3), (26, 12), (34, 8)] {
        assert!(flora.apply(&world, FloraCommand::Seed { x, z, species: Plant::Vaulttree, wood }), "fixture: a vaulttree at ({x}, {z})");
    }
    let mut fauna = Fauna::new(config());
    fauna.set_births_enabled(false);
    let sp = seedporter(&mut fauna, &world, 12, 8);
    let lift = in_band_lift(&fauna, sp);
    let p = animal(&fauna, sp).pose;
    let bw = bellwing(&mut fauna, &world, p.x, p.z, SURFACE_M + lift);
    hold_over_its_back(&mut fauna, sp, bw, lift);
    assert_over_its_back(&fauna, sp, bw);
    {
        let phys = *fauna.config.founder(SP);
        let fv = flora.view();
        let hosts = fv
            .stands
            .iter()
            .filter(|s| crate::treecheck::may_hold_hidden_food(&fauna, &fv, &phys, crate::treecheck::Host::Stand(s)))
            .count();
        assert_eq!(hosts, 3, "fixture: three check hosts");
    }
    let replan = fauna.config.teachers.press_replan_s;
    assert!(replan > 0.0 && replan.is_finite(), "fixture: a pressed walk re-plans");
    let horizon = cubarium_voxel::ticks_at_least_one(10.0 * replan) as usize;
    let mut aimed = None;
    let mut switches0 = 0;
    for k in 0..horizon * 4 {
        hold_over_its_back(&mut fauna, sp, bw, lift);
        fauna.step(&world, &mut flora);
        if aimed.is_none() && crate::treecheck::aim_of(&fauna, sp).is_some() {
            aimed = Some(k);
            switches0 = fauna.check_tally().switches;
        }
        if aimed.is_some_and(|t| k >= t + horizon) {
            break;
        }
    }
    let t = aimed.expect("fixture: it sets out on a check walk");
    let tally = fauna.check_tally();
    assert_eq!(
        tally.switches - switches0,
        0,
        "no check walk replaced an aim not reached in the {horizon} ticks from its first aim (tick {t}): {tally:?}"
    );
}

/// **The catch waits only for a prey its strike can meet.** A hungry seedporter on the ground
/// with a bellwing perched over its back, inside its strike band in height but nearer its
/// centre than the strike capsule reaches back from its jaw, is not held in the catch's wait:
/// no turn in place brings that bellwing into the capsule, and the probe's wait lasted ten
/// minutes.
#[test]
fn a_seedporter_does_not_wait_for_a_bellwing_over_its_back_that_its_strike_cannot_meet() {
    let world = world();
    let mut flora = Flora::new(flora_config());
    let mut c = config();
    c.founders[SP.index()].glider.as_mut().expect("a glider").check_search_m = 0.0;
    let mut fauna = Fauna::new(c);
    fauna.set_births_enabled(false);
    let sp = seedporter(&mut fauna, &world, 12, 8);
    let lift = in_band_lift(&fauna, sp);
    let p = animal(&fauna, sp).pose;
    let bw = bellwing(&mut fauna, &world, p.x, p.z, SURFACE_M + lift);
    hold_over_its_back(&mut fauna, sp, bw, lift);
    assert_over_its_back(&fauna, sp, bw);
    let replan = fauna.config.teachers.press_replan_s;
    let horizon = cubarium_voxel::ticks_at_least_one(replan.max(1.0)) as usize;
    let mut waited = 0;
    for _ in 0..horizon {
        hold_over_its_back(&mut fauna, sp, bw, lift);
        fauna.step(&world, &mut flora);
        waited += usize::from(animal(&fauna, sp).hunt.mode == HuntMode::Wait);
    }
    assert_eq!(waited, 0, "it waited {waited} of {horizon} ticks for a bellwing over its back");
}

// ------------------------------------------------------------------ STILL-REST

/// STILL-REST: the rock plateau's last column; east of it the ground drops `PLATEAU_H` voxels.
const LIP_X: i64 = 12;
/// The plateau's height over the soil, voxels: deeper than the seedporter steps down.
const PLATEAU_H: u32 = 6;

/// [`world`] with a rock plateau `PLATEAU_H` voxels over the soil for `x ≤ LIP_X` when `ledge`.
fn ledge_world(ledge: bool) -> World {
    let mut w = world();
    if ledge {
        let c = w.config().clone();
        for z in 0..c.depth {
            for x in 0..=LIP_X {
                for y in 3..3 + PLATEAU_H {
                    w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Rock });
                }
            }
        }
    }
    w
}

/// A distance, centre to centre, at which the seedporter's catch waits for a prey: in
/// `catch_wait_target`'s window, a tenth of the strike's reach in from its far end (beyond the
/// jaw by more than the two bodies' radii, so only a lunge meets it).
fn wait_distance(fauna: &Fauna, sp: u64, bw: u64) -> f64 {
    let a = animal(fauna, sp);
    let b = animal(fauna, bw);
    let g = crate::body_of(&fauna.config, &a).expect("a body");
    let pg = crate::body_of(&fauna.config, &b).expect("a body");
    let h = fauna.config.founder(SP).hunter.expect("the seedporter's catch");
    let radii = g.footprint_radius() + pg.footprint_radius();
    let back = h.jaw_forward_length_fraction * g.length_m - radii;
    let reach = (h.jaw_forward_length_fraction + h.strike_reach_length_fraction) * g.length_m + radii;
    assert!(back < reach, "fixture: a wait window");
    let d = reach - 0.1 * h.strike_reach_length_fraction * g.length_m;
    assert!(d - h.jaw_forward_length_fraction * g.length_m > radii, "fixture: beyond the jaw's reach without a lunge");
    d
}

/// Keep bellwing `bw` perched at `at` while it lives.
fn hold_at(fauna: &mut Fauna, bw: u64, at: Pose) {
    if fauna.view().animal(bw).is_none() {
        return;
    }
    let mut b = animal_mut(fauna, bw);
    b.pose = at;
    b.mobility.mode = MobilityMode::Perched;
    b.mobility.falling = false;
}

/// A hungry seedporter at the plateau's lip (or the same place on the plain), facing east,
/// a bellwing held perched in its catch's wait window ahead of it and in its strike band
/// (over the drop, on the ledge), stepped for `ticks`: the ticks it was held in the wait,
/// and whether it struck (or the bellwing died).
fn lip_scene(ledge: bool, ticks: usize) -> (usize, bool) {
    let world = ledge_world(ledge);
    let mut flora = Flora::new(flora_config());
    let mut c = config();
    c.founders[SP.index()].glider.as_mut().expect("a glider").check_search_m = 0.0;
    let mut fauna = Fauna::new(c);
    fauna.set_births_enabled(false);
    let sp = seedporter(&mut fauna, &world, LIP_X, 8);
    // At the lip itself, its centre a few centimetres from the edge (the probe's body stood
    // 2.6 cm from it).
    animal_mut(&mut fauna, sp).pose.x = (LIP_X + 1) as f64 * V - 0.03;
    let top = crate::surface_m(animal(&fauna, sp).site.y, V);
    let want = if ledge { SURFACE_M + f64::from(PLATEAU_H) * V } else { SURFACE_M };
    assert!((top - want).abs() < 1e-9, "fixture: it stands on {} ({top} m)", if ledge { "the plateau" } else { "the plain" });
    let lift = in_band_lift(&fauna, sp);
    let p = animal(&fauna, sp).pose;
    let bw = bellwing(&mut fauna, &world, p.x + 0.3, p.z, top + lift);
    let at = Pose { x: p.x + wait_distance(&fauna, sp, bw), y_m: top + lift, ..animal(&fauna, bw).pose };
    hold_at(&mut fauna, bw, at);
    {
        let a = animal(&fauna, sp);
        let b = animal(&fauna, bw);
        assert!(crate::is_prey_of(&fauna.config, &a, &b), "fixture: the bellwing is its prey");
        let g = crate::body_of(&fauna.config, &a).expect("a body");
        let pg = crate::body_of(&fauna.config, &b).expect("a body");
        let h = fauna.config.founder(SP).hunter.expect("the seedporter's catch");
        assert!(crate::step::in_strike_band(&world.view(), &a, &g, &h, &b, &pg), "fixture: in its strike band");
        if ledge {
            let drop_m = f64::from(PLATEAU_H) * V;
            assert!(fauna.config.founder(SP).step_down_m < drop_m, "fixture: the lip is deeper than it steps down");
            assert!(b.pose.x > (LIP_X + 1) as f64 * V, "fixture: the bellwing hangs past the lip");
        }
    }
    let (mut waited, mut struck) = (0, false);
    for _ in 0..ticks {
        hold_at(&mut fauna, bw, at);
        fauna.step(&world, &mut flora);
        let Some(a) = fauna.view().animal(sp).copied() else { break };
        waited += usize::from(a.hunt.mode == HuntMode::Wait);
        struck |= a.strike.is_some() || fauna.view().animal(bw).is_none();
    }
    (waited, struck)
}

/// **STILL-REST: the catch waits only for a prey its lunge reaches once faced.** A hungry
/// seedporter on a plateau's lip with a bellwing hanging ahead of it past the lip — in its
/// strike band, in its wait window — cannot reach it: its lunge does not step off the lip, so
/// no turn in place ever brings a strike, and it is never held in the wait for it (the probe:
/// a seedporter faced such a bellwing for minutes, hungry, without a bite). The same bellwing
/// at the same place on the plain is struck.
#[test]
fn a_seedporter_on_a_ledge_lip_does_not_wait_for_a_bellwing_its_lunge_cannot_reach() {
    let horizon = cubarium_voxel::ticks_at_least_one(fauna_replan_s()) as usize;
    let (_, struck) = lip_scene(false, horizon);
    assert!(struck, "fixture: on the plain it strikes the bellwing in its window");
    let (waited, _) = lip_scene(true, horizon);
    assert_eq!(waited, 0, "it waited {waited} of {horizon} ticks for a bellwing its lunge cannot reach");
}

fn fauna_replan_s() -> f64 {
    let replan = crate::larva::insect_config().teachers.press_replan_s;
    assert!(replan > 0.0 && replan.is_finite(), "fixture: a pressed walk re-plans");
    2.0 * replan.max(1.0)
}

/// **STILL-REST: a climbing seedporter is never held in the catch's wait.** Climbing it
/// neither turns nor strikes, so a wait for prey could never end: a hungry seedporter on a
/// stem, a bellwing in its strike band and wait window on the ground by the stem (a prey its
/// lunge would reach from there, faced), climbs on and is never in the wait (the probe: one
/// held on a stem by a littershredder for minutes, turning in place without a bite).
#[test]
fn a_climbing_seedporter_climbs_on_rather_than_waiting_for_prey() {
    let world = world();
    let mut flora = Flora::new(flora_config());
    let wood = flora.config().species(Plant::Vaulttree).wood_max;
    assert!(flora.apply(&world, FloraCommand::Seed { x: 20, z: 8, species: Plant::Vaulttree, wood }), "fixture: the vaulttree");
    let mut c = config();
    c.founders[SP.index()].glider.as_mut().expect("a glider").check_search_m = 0.0;
    let mut fauna = Fauna::new(c);
    fauna.set_births_enabled(false);
    let sp = seedporter(&mut fauna, &world, 19, 8);
    let horizon = cubarium_voxel::ticks_at_least_one(fauna_replan_s()) as usize;
    let mut on = false;
    for _ in 0..horizon {
        fauna.step(&world, &mut flora);
        if animal(&fauna, sp).mobility.mode == MobilityMode::Climb {
            on = true;
            break;
        }
    }
    assert!(on, "fixture: walking east into the stem it climbs it");
    let lift = in_band_lift(&fauna, sp);
    let p = animal(&fauna, sp);
    let bw = bellwing(&mut fauna, &world, p.pose.x - 0.3, p.pose.z, SURFACE_M + lift);
    let ahead = wait_distance(&fauna, sp, bw);
    let place = |fauna: &mut Fauna| {
        let p = animal(fauna, sp);
        let mut b = animal_mut(fauna, bw);
        b.pose.x = p.pose.x - ahead;
        b.pose.z = p.pose.z;
        b.pose.y_m = SURFACE_M + lift;
        b.mobility.mode = MobilityMode::Perched;
        b.mobility.falling = false;
    };
    place(&mut fauna);
    {
        let a = animal(&fauna, sp);
        let b = animal(&fauna, bw);
        let g = crate::body_of(&fauna.config, &a).expect("a body");
        let pg = crate::body_of(&fauna.config, &b).expect("a body");
        let h = fauna.config.founder(SP).hunter.expect("the seedporter's catch");
        let view = world.view();
        assert!(crate::is_prey_of(&fauna.config, &a, &b), "fixture: the bellwing is its prey");
        assert!(crate::step::in_strike_band(&view, &a, &g, &h, &b, &pg), "fixture: in its strike band");
        assert!(crate::step::faced_lunge_meets(&fauna.config, &view, &a, &g, &h, &b), "fixture: a lunge from there, faced, would reach it");
    }
    let y0 = animal(&fauna, sp).pose.y_m;
    let mut waited = 0;
    for _ in 0..horizon {
        if animal(&fauna, sp).mobility.mode != MobilityMode::Climb {
            break;
        }
        place(&mut fauna);
        fauna.step(&world, &mut flora);
        waited += usize::from(animal(&fauna, sp).hunt.mode == HuntMode::Wait);
    }
    let a = animal(&fauna, sp);
    assert_eq!(waited, 0, "it waited {waited} ticks on the stem");
    assert!(a.pose.y_m > y0 || a.mobility.mode != MobilityMode::Climb, "it climbed on ({y0} m to {} m, {:?})", a.pose.y_m, a.mobility.mode);
}

#[path = "still_rest_catch_indep_tests.rs"]
mod still_rest_catch_indep;
