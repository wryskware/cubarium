//! **COLONIST-BODY** (implementer's checks; `design/colony-sim-roadmap-2026-10-19.md` §5 P0):
//! the colonist lineage on the predation fixture's small plains, driven by its own heuristic
//! through the whole tick. It eats fruit it reaches and meat under it, sleeps by its rhythm at
//! night, runs from a Veilhound coming at it, is a hound's prey by the size window like any
//! animal, and never comes into breeding by the animal rule (the switch off; on, it would).
//! A child of `step` beside the predation files, sharing their fixture.
//!
//! Every case reads the thresholds it relies on from the config (or sets them); no shipped
//! number is asserted.

use super::predation_fixture::*;
use crate::{Activity, Fauna, FaunaConfig, Food, Founder, StartingStores, State};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Command as FloraCommand, Deposit, DepositKind, Flora, FloraConfig, Site, Species as Plant};

const COL: Founder = Founder::Colonist;
const VH: Founder = Founder::Chorister;

/// Hungry enough to eat at once: a grown body with a third of a reserve.
const HUNGRY: StartingStores = StartingStores { body: 1.0, reserve: 0.3 };

/// The hunting fixture's table with remote senses every tick and births off for every lineage
/// but where a case turns them on.
fn config() -> FaunaConfig {
    let mut c = hunting_config();
    c.perception.remote_hz = f64::from(crate::TICK_HZ);
    c
}

/// A colonist at `(x_m, LANE_Z)` facing `heading`, driven by its own heuristic.
fn colonist(fauna: &mut Fauna, world: &World, x_m: f64, heading: f64, stores: StartingStores) -> u64 {
    let id = introduce(fauna, world, COL, stores);
    place(fauna, id, x_m, LANE_Z, heading);
    let teachers = fauna.config.teachers;
    fauna.controllers.set(id, crate::heuristic(COL, teachers));
    id
}

fn eaten(fauna: &Fauna, food: Food) -> f64 {
    fauna.ledger.eaten_by_founder_food[COL.index()][food.index()]
}

/// Lanternberries that hang fruit fast and never drop it (the seedporter cases' fixture).
fn fruit_flora() -> FloraConfig {
    let mut c = FloraConfig::default();
    c.lanternberry.fruit_per_s = 1e-3;
    // FRUIT-RAIN off: this fixture's root water is not its question.
    c.lanternberry.fruit_dry_water = 0.0;
    c.lanternberry.fruit_wet_water = 0.0;
    c.lanternberry.fruit_cap = 2e-3;
    c.lanternberry.fruit_drop_s = 1e9;
    c.lanternberry.fruit_mineral_fraction = 0.01;
    c.lanternberry.propagule_rate = 0.0;
    c.lanternberry.flower_s = 0.0;
    c.lanternberry.fruit_rest_s = 0.0;
    c
}

/// **It picks the fruit it reaches.** A hungry colonist standing at a fruiting lanternberry
/// at noon eats fruit (its lineage's books and the stand's crop both move); with the crop
/// gone (no fruit on the stand), it eats none.
#[test]
fn a_hungry_colonist_picks_the_fruit_it_reaches() {
    for fruiting in [true, false] {
        let mut world = at_hour(12.0, 401);
        let mut fc = fruit_flora();
        if !fruiting {
            fc.lanternberry.fruit_per_s = 0.0;
        }
        let mut flora = Flora::new(fc);
        let (sx, sz) = (12i64, (LANE_Z / VOXEL_M) as u32);
        let wood = flora.config().species(Plant::Lanternberry).wood_max;
        assert!(flora.apply(&world, FloraCommand::Seed { x: sx, z: sz, species: Plant::Lanternberry, wood }));
        for _ in 0..40 {
            flora.step(&mut world);
        }
        let site = flora.view().stands.iter().find(|s| i64::from(s.site.x) == sx).expect("the stand").site;
        let crop = flora.view().stand_at(site).expect("the stand").fruit;
        assert_eq!(crop > 0.0, fruiting, "fixture: the stand's crop");
        let mut fauna = Fauna::new(config());
        fauna.set_births_enabled(false);
        // One cell west of the stand, facing it.
        colonist(&mut fauna, &world, (sx as f64 - 0.5) * VOXEL_M, EAST, HUNGRY);
        let ate = step_until(&mut fauna, &world, &mut flora, 400, |f| eaten(f, Food::Fruit) > 0.0);
        if fruiting {
            assert!(ate.is_some(), "a hungry colonist at a stand in fruit eats it");
            assert!(flora.view().stand_at(site).expect("the stand").fruit < crop, "the stand's crop is what it ate");
        } else {
            assert!(ate.is_none(), "no fruit, none eaten: {}", eaten(&fauna, Food::Fruit));
        }
    }
}

/// **Meat is food.** A hungry colonist standing on a carcass's carrion eats it; the same
/// colonist with carrion off its diet eats none.
#[test]
fn a_hungry_colonist_eats_the_carrion_it_stands_on() {
    for meat in [true, false] {
        let world = clock_off(402);
        let mut flora = Flora::new(FloraConfig::default());
        let mut c = config();
        c.founders[COL.index()].scavenge_carrion = true;
        if !meat {
            c.founders[COL.index()].diet = crate::Diet::only(Food::Fruit);
        }
        let mut fauna = Fauna::new(c);
        fauna.set_births_enabled(false);
        let x = 3.0;
        let id = colonist(&mut fauna, &world, x, EAST, HUNGRY);
        let at = animal(&fauna, id).site;
        assert_eq!(at, Site { x: (x / VOXEL_M) as u32, y: SURFACE_Y, z: (LANE_Z / VOXEL_M) as u32 });
        assert!(flora.deposit(at, Deposit { kind: DepositKind::Carrion, organic: 5.0, mineral: 0.25, energy: 10.0 }));
        let ate = step_until(&mut fauna, &world, &mut flora, 200, |f| eaten(f, Food::Carrion) > 0.0);
        assert_eq!(ate.is_some(), meat, "carrion eaten with it on the diet ({meat}): {}", eaten(&fauna, Food::Carrion));
    }
}

/// **It sleeps by night and works by day.** Fed colonists at midnight spend more ticks
/// asleep than awake; at noon, more awake than asleep (its diurnal leaning; the orderings only).
#[test]
fn a_fed_colonist_sleeps_more_at_midnight_than_at_noon() {
    let mut asleep_share = Vec::new();
    for hour in [0.0, 12.0] {
        let world = at_hour(hour, 403);
        let mut flora = Flora::new(FloraConfig::default());
        let mut fauna = Fauna::new(crate::rhythm::fixed_config());
        fauna.set_births_enabled(false);
        let c = fauna.config.founders[COL.index()];
        assert_eq!(c.active, Activity::Leaning, "fixture: the colonist leans (its rhythm), not on/off");
        let ids: Vec<u64> =
            (0..4).map(|k| colonist(&mut fauna, &world, 1.0 + 2.5 * f64::from(k), EAST, StartingStores::FULL)).collect();
        let (mut asleep, mut n) = (0u32, 0u32);
        for t in 0..3000 {
            fauna.step_with(&world, &mut flora, 1);
            if t >= 600 {
                for &id in &ids {
                    n += 1;
                    if fauna.view().animal(id).is_some_and(|a| a.state == State::Asleep) {
                        asleep += 1;
                    }
                }
            }
        }
        asleep_share.push(f64::from(asleep) / f64::from(n));
    }
    assert!(asleep_share[0] > 0.5, "midnight: asleep {:.2} of ticks", asleep_share[0]);
    assert!(asleep_share[1] < 0.5, "noon: asleep {:.2} of ticks", asleep_share[1]);
}

/// **It runs from a Veilhound coming at it.** A colonist with a hound walking at it from half
/// its flight start distance is fleeing it within a second (its own senses and vigilance:
/// the hound is a threat because the colonist is on its prey list); with the colonist off the
/// hound's list, the same hound is no threat and it never flees.
#[test]
fn a_colonist_runs_from_a_veilhound_coming_at_it() {
    for listed in [true, false] {
        let world = clock_off(404);
        let mut flora = Flora::new(FloraConfig::default());
        let mut c = config();
        c.founders[COL.index()].active = Activity::Always;
        c.founders[VH.index()].active = Activity::Always;
        if !listed {
            c.founders[VH.index()].hunter.as_mut().expect("the hound hunts").prey[COL.index()] = false;
        }
        let start = c.founders[COL.index()].vigilance.flee_start_m;
        assert!(start > 0.0, "fixture: the colonist has a flight");
        let mut fauna = Fauna::new(c);
        fauna.set_births_enabled(false);
        let col = colonist(&mut fauna, &world, 2.0, EAST, StartingStores::FULL);
        let hound = introduce(&mut fauna, &world, VH, StartingStores::FULL);
        place(&mut fauna, hound, 2.0 + 0.5 * start, LANE_Z, WEST);
        drive(&mut fauna, hound, 1.0, false);
        let fled = step_until(&mut fauna, &world, &mut flora, crate::TICK_HZ, |f| {
            f.percept(col).is_some_and(|p| p.vigil.fleeing && p.vigil.flee_id == hound)
        });
        assert_eq!(fled.is_some(), listed, "a hound coming at it, the colonist on its list: {listed}");
    }
}

/// **A hound's prey by the size window, like any animal.** For a grown hound and a grown
/// colonist, `is_prey_of` is exactly the window rule on the colonist's size (its list entry on);
/// off the list, never. A lanternjaw's answer is its own window rule too.
#[test]
fn a_colonist_is_prey_by_the_size_window_like_any_animal() {
    let world = clock_off(405);
    for listed in [true, false] {
        let mut c = config();
        for h in [VH, Founder::Lanternjaw] {
            c.founders[h.index()].hunter.as_mut().expect("a hunter").prey[COL.index()] = listed;
        }
        let mut fauna = Fauna::new(c);
        let col = colonist(&mut fauna, &world, 2.0, EAST, StartingStores::FULL);
        for h in [VH, Founder::Lanternjaw] {
            let id = introduce(&mut fauna, &world, h, StartingStores::FULL);
            place(&mut fauna, id, 5.0, LANE_Z, WEST);
            let (hunter, prey) = (animal(&fauna, id), animal(&fauna, col));
            let cfg = fauna.config();
            let p = cfg.founder(h);
            let window = p.hunter.expect("a hunter").prey_max_ratio * p.size(hunter.body);
            let expect = listed && crate::predation::window_size(cfg, &prey) <= window;
            assert_eq!(crate::predation::is_prey_of(cfg, &hunter, &prey), expect, "{} on a colonist, listed {listed}", h.name());
        }
    }
}

/// **It does not breed by the animal rule.** A grown, full colonist is never eligible to
/// conceive (its `reproduction.breeds` off); the same body with the switch on is.
#[test]
fn a_full_grown_colonist_never_comes_into_breeding_unless_the_switch_is_on() {
    for breeds in [false, true] {
        let world = clock_off(406);
        let mut flora = Flora::new(FloraConfig::default());
        let mut c = config();
        c.founders[COL.index()].core.reproduction.breeds = breeds;
        let mut fauna = Fauna::new(c);
        let id = colonist(&mut fauna, &world, 2.0, EAST, StartingStores::FULL);
        let core = fauna.config.founder(COL).core;
        {
            let mut a = animal_mut(&mut fauna, id);
            a.body = core.body_max;
            a.reserve = core.reserve_of(core.body_max);
        }
        for _ in 0..3 {
            fauna.step_with(&world, &mut flora, 1);
        }
        assert_eq!(animal(&fauna, id).reproduction.eligible_now, breeds, "breeds {breeds}");
    }
}

/// A flat soil field 24 × 12 m at the fixture's voxel, clock off: room for a hound to walk
/// past a colonist rather than along a lane.
fn field(seed: u64) -> World {
    use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material};
    let (width, depth) = (96u32, 48u32);
    let mut w = World::empty(VoxelConfig {
        width,
        height: 8,
        depth,
        voxel_m: VOXEL_M,
        seed,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=SURFACE_Y {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// Whether a colonist at (6, 6) m facing east flees, within two seconds, a walking hound
/// placed `(dx, dz)` metres from it and walking with heading `heading` (radians, from `+z`
/// toward `+x`), with the colonist's `read_hunt` set to `read` (its cone set to 45° here).
fn flees_walker(seed: u64, read: bool, (dx, dz): (f64, f64), heading: f64) -> bool {
    let world = field(seed);
    let mut flora = Flora::new(FloraConfig::default());
    let mut c = config();
    c.founders[COL.index()].active = Activity::Always;
    c.founders[VH.index()].active = Activity::Always;
    let vg = &mut c.founders[COL.index()].vigilance;
    vg.read_hunt = read;
    vg.hunt_facing_deg = 45.0;
    // Every placement below lies well inside the flight start distance (the shyest dial).
    assert!(dx.hypot(dz) < 0.5 * vg.flee_start_m, "fixture: the hound starts inside the flight distance");
    let mut fauna = Fauna::new(c);
    fauna.set_births_enabled(false);
    let col = introduce(&mut fauna, &world, COL, StartingStores::FULL);
    place(&mut fauna, col, 6.0, 6.0, EAST);
    let teachers = fauna.config.teachers;
    fauna.controllers.set(col, crate::heuristic(COL, teachers));
    let hound = introduce(&mut fauna, &world, VH, StartingStores::FULL);
    place(&mut fauna, hound, 6.0 + dx, 6.0 + dz, heading);
    drive(&mut fauna, hound, 1.0, false);
    step_until(&mut fauna, &world, &mut flora, 2 * crate::TICK_HZ, |f| f.percept(col).is_some_and(|p| p.vigil.fleeing && p.vigil.flee_id == hound)).is_some()
}

/// **FLEE-SITE-2: a colonist reads a hound's body language** (the loftstrider's LS-CALM read,
/// `vigilance.read_hunt`). A hound it sees walking past it (headed across, its heading more
/// than the cone off the bearing to the colonist and widening as it goes) or walking straight
/// off is not fled, though it starts well inside the flight distance; the same hound from the
/// same place walking at it is. With the read off, the hound walking past is fled (the old
/// rule: any hunter seen moving presses).
#[test]
fn a_colonist_does_not_flee_a_hound_walking_past_or_off_but_flees_one_walking_at_it() {
    // 3.5 m ahead and 1.5 m to the side: the bearing from the hound to the colonist is about
    // 67° off `+z`, so a hound headed `+z` walks past it, outside a 45° cone all the way.
    let (dx, dz): (f64, f64) = (3.5, -1.5);
    let at_it = (-dx).atan2(-dz);
    assert!(!flees_walker(411, true, (dx, dz), 0.0), "walking past it: watched, not fled");
    assert!(!flees_walker(412, true, (dx, 0.0), EAST), "walking straight off: not fled");
    assert!(flees_walker(413, true, (dx, dz), at_it), "walking at it from the same place: fled");
    assert!(flees_walker(414, false, (dx, dz), 0.0), "read off: the hound walking past is fled");
}

// ------------------------------------------------------------------ FLEE-SITE-TESTS (independent)

/// Whether a colonist at (6, 6) m facing east flees, within two seconds, a hound placed
/// `(dx, dz)` m from it walking with heading `heading` (radians from `+z` toward `+x`): the
/// hound's distance from it when the flight began, if it fled. The
/// colonist's own vigilance row decides whether it reads the hunt (the switch is not set
/// here); its cone, `hunt_facing_deg`, is set to 45° so the cases sit well clear of it. With
/// `deaf_eyes`, its sight is off and it only hears (hearing range set to the ring's scale).
fn colonist_flees_walking_hound(seed: u64, (dx, dz): (f64, f64), heading: f64, deaf_eyes: bool) -> Option<f64> {
    let world = field(seed);
    let mut flora = Flora::new(FloraConfig::default());
    let mut c = config();
    c.founders[COL.index()].active = Activity::Always;
    c.founders[VH.index()].active = Activity::Always;
    c.founders[COL.index()].vigilance.hunt_facing_deg = 45.0;
    if deaf_eyes {
        let s = &mut c.founders[COL.index()].senses;
        s.sight_m = 0.0;
        s.sight_night_m = 0.0;
        s.tremor_m = 0.0;
        s.hearing_m = 10.0;
        s.hearing_min = 0.0;
    }
    let start = c.founders[COL.index()].vigilance.flee_start_m;
    assert!(dx.hypot(dz) < 0.6 * start, "fixture: the hound starts well inside the flight distance");
    let mut fauna = Fauna::new(c);
    fauna.set_births_enabled(false);
    let col = introduce(&mut fauna, &world, COL, StartingStores::FULL);
    place(&mut fauna, col, 6.0, 6.0, EAST);
    let teachers = fauna.config.teachers;
    fauna.controllers.set(col, crate::heuristic(COL, teachers));
    let hound = introduce(&mut fauna, &world, VH, StartingStores::FULL);
    place(&mut fauna, hound, 6.0 + dx, 6.0 + dz, heading);
    drive(&mut fauna, hound, 1.0, false);
    step_until(&mut fauna, &world, &mut flora, 2 * crate::TICK_HZ, |f| f.percept(col).is_some_and(|p| p.vigil.fleeing && p.vigil.flee_id == hound))?;
    let (c, h) = (animal(&fauna, col).pose, animal(&fauna, hound).pose);
    Some((c.x - h.x).hypot(c.z - h.z))
}

/// **FLEE-SITE-2 (independent): the colonist reads a hound's heading, by its own row.** A hound
/// it sees 3.6 m ahead walking across its front (heading `+z`, 56° off the bearing to it at the
/// start and widening) is watched, not fled; the same hound from the same place walking at it
/// is fled while still well off (not only once it is in contact, where other rules take over).
/// A hound it only hears walking past is still fled: body language is read by sight.
#[test]
fn flee_site_indep_a_colonist_watches_a_seen_passer_flees_a_seen_approach_and_a_heard_passer() {
    let (dx, dz): (f64, f64) = (3.0, -2.0);
    let past = 0.0;
    let at_it = (-dx).atan2(-dz);
    let d0 = dx.hypot(dz);
    assert_eq!(colonist_flees_walking_hound(431, (dx, dz), past, false), None, "a seen hound walking past is watched, not fled");
    let at = colonist_flees_walking_hound(432, (dx, dz), at_it, false);
    assert!(at.is_some_and(|d| d > 0.5 * d0), "a seen hound walking at it is fled while still off: fled with it at {at:?} m of {d0:.2}");
    assert!(colonist_flees_walking_hound(433, (dx, dz), past, true).is_some(), "a hound only heard walking past is fled");
}

/// **A hand picker takes the fruit of a recruit beneath a sward** (STILL-REST-4): a face may
/// hold a bloomcrown beneath its top plant (`FaceLayer::Under`, a woody recruit in a
/// springturf sward). A hungry colonist beside it reaches that bloomcrown's fruit, the face's
/// only fruit, and eats it: the bite takes from the stand its hands found. The bite had taken
/// from the face's top plant, which hangs none, so it took nothing while the fruit in reach
/// held it there (the bellwing sip's bug, STILL-REST-3, in the fruit bite).
#[test]
fn a_hungry_colonist_eats_the_fruit_of_a_bloomcrown_beneath_a_sward() {
    use cubarium_voxel_flora::FaceLayer;
    let mut world = at_hour(12.0, 404);
    let mut fc = FloraConfig::default();
    fc.groundcover_field = false;
    fc.bloomcrown.fruit_per_s = 1e-3;
    // FRUIT-RAIN off: this fixture's root water is not its question.
    fc.bloomcrown.fruit_dry_water = 0.0;
    fc.bloomcrown.fruit_wet_water = 0.0;
    fc.bloomcrown.fruit_cap = 2e-3;
    fc.bloomcrown.fruit_drop_s = 1e9;
    fc.bloomcrown.fruit_mineral_fraction = 0.01;
    fc.bloomcrown.propagule_rate = 0.0;
    fc.bloomcrown.flower_s = 0.0;
    fc.bloomcrown.fruit_rest_s = 0.0;
    let mut flora = Flora::new(fc);
    let (sx, sz) = (12i64, (LANE_Z / VOXEL_M) as u32);
    let turf = flora.config().species(Plant::Springturf).wood_max;
    assert!(flora.apply(&world, FloraCommand::Seed { x: sx, z: sz, species: Plant::Springturf, wood: turf }));
    let site = flora.view().stands.iter().find(|s| i64::from(s.site.x) == sx && s.site.z == sz).expect("the sward").site;
    // A bloomcrown small enough to stay beneath the sward, grown enough to fruit.
    let wood = 0.23 * flora.config().species(Plant::Bloomcrown).wood_max;
    assert!(flora.apply(&world, FloraCommand::SeedBeneath { site, species: Plant::Bloomcrown, wood }));
    for _ in 0..40 {
        flora.step(&mut world);
    }
    let crop = {
        let v = flora.view();
        let top = v.stand_in(site, FaceLayer::Plant).expect("the sward");
        let under = v.stand_in(site, FaceLayer::Under).expect("fixture: the bloomcrown beneath it");
        assert_eq!((top.species, under.species), (Plant::Springturf, Plant::Bloomcrown), "fixture: the bloomcrown is the face's second plant");
        assert_eq!(top.fruit, 0.0, "fixture: the sward hangs no fruit");
        assert!(under.fruit > 0.0, "fixture: the bloomcrown hangs fruit: {}", under.fruit);
        under.fruit
    };
    let mut fauna = Fauna::new(config());
    fauna.set_births_enabled(false);
    colonist(&mut fauna, &world, (sx as f64 - 0.5) * VOXEL_M, EAST, HUNGRY);
    let ate = step_until(&mut fauna, &world, &mut flora, 400, |f| eaten(f, Food::Fruit) > 0.0);
    assert!(ate.is_some(), "a hungry colonist at the bloomcrown's fruit eats it");
    let left = flora.view().stand_in(site, FaceLayer::Under).expect("the bloomcrown").fruit;
    assert!(left < crop, "the fruit came off the bloomcrown: {crop} -> {left}");
}

#[path = "still_rest_34_fruit_indep_tests.rs"]
mod still_rest_34_fruit_indep;
