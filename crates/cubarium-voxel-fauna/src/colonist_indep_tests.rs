//! **COLONIST-BODY-TESTS** (the independent pass; `design/colony-sim-roadmap-2026-10-19.md` §5
//! P0, the COLONIST-BODY brief): the colonist lineage's new mechanisms, each against the
//! defect it would have. A child of `step`, so it reaches the patrol, the predation fixture
//! and the layer's books. Written from the brief before the implementer's tests were read.
//!
//! - **The patrol gate**: an unfounded, unplaced colonist lineage leaves every hunter's
//!   patrol exactly as if the colonist were on no prey list at all; one placed colonist does
//!   bring its foods into the patrol.
//! - **Hand reach**: a colonist picks fruit within its hands' reach (the body's radius plus
//!   its mouth reach, both from the config) and not beyond it, not out of rock, and the books
//!   close with nothing taken twice when a seedporter feeds from the same crown.
//! - **No breeding**: well fed and paired under a rule it would breed by, it never conceives;
//!   the same case with the switch on does (the case can tell).
//! - **Prey like any animal**: in a hunter's size window a colonist is prey exactly when a
//!   frondgrazer of the same window size is.
//!
//! No tuned default is asserted: every number a case depends on is set by the case or read
//! from the config it runs.

use super::predation_fixture::*;
use crate::{Actions, Activity, Command, Fauna, FaunaConfig, Food, Founder, HuntConfig, Pose, Scripted, StartingStores};
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, Deposit, DepositKind, Flora, FloraConfig, Site, Species as Plant};

const COL: Founder = Founder::Colonist;
const LJ: Founder = Founder::Lanternjaw;
const SP: Founder = Founder::Seedporter;
const V: f64 = VOXEL_M;
/// Hungry enough to feed, grown.
const HUNGRY: StartingStores = StartingStores { body: 1.0, reserve: 0.3 };

// ------------------------------------------------------------------ the patrol gate

/// Every lineage awake, the patrol on and never exploring, the colonist founded nowhere
/// (set here, not read from the default).
fn patrol_config() -> FaunaConfig {
    let mut c = hunting_config();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    c.founders[COL.index()].founding_count = 0;
    c.hunt = HuntConfig { patrol: true, patrol_explore: 0.0, ..HuntConfig::default() };
    c
}

/// Carrion on the 2 × 2 faces around `(x_m, z_m)` (a food of the colonist's diet).
fn carrion_patch(flora: &mut Flora, x_m: f64, z_m: f64) {
    let (cx, cz) = ((x_m / V).round() as u32, (z_m / V).round() as u32);
    for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        assert!(flora.deposit(
            Site { x: cx + dx - 1, y: SURFACE_Y, z: cz + dz - 1 },
            Deposit { kind: DepositKind::Carrion, organic: 1.0, mineral: 0.05, energy: 2.0 },
        ));
    }
}

/// A lanternjaw on its own heuristic at `(x, z)` facing east.
fn patroller(fauna: &mut Fauna, world: &World, x: f64) -> u64 {
    let id = introduce(fauna, world, LJ, HUNTING);
    place(fauna, id, x, LANE_Z, EAST);
    let teachers = fauna.config.teachers;
    fauna.controllers.set(id, crate::controller::heuristic(LJ, teachers));
    id
}

/// A hunter table that hunts only the frondgrazer and the colonist (`colonist` false: only
/// the frondgrazer). The plain has no foliage, so of the two only the colonist's carrion can
/// cue a patch.
fn grazer_and_colonist(fauna: &Fauna, colonist: bool) -> crate::Hunter {
    let mut h = hunter(fauna);
    h.prey = [false; Founder::COUNT];
    h.prey[Founder::Browser.index()] = true;
    h.prey[COL.index()] = colonist;
    h
}

/// The patrol's picks over `n` choices at spaced ticks: the point and the face walked to.
fn picks(fauna: &mut Fauna, world: &World, flora: &Flora, id: u64, h: &crate::Hunter, n: u64) -> Vec<((f64, f64), Option<(u32, u32, u32)>)> {
    let i = fauna.animals().iter().position(|a| a.id == id).expect("the patroller");
    (0..n)
        .map(|t| {
            fauna.tick = t * 997;
            let p = fauna.lane(|cx| crate::hunt::choose_patch(cx, i, &world.view(), &flora.view(), h));
            (p, fauna.animals()[i].hunt.patch_face)
        })
        .collect()
}

fn near(p: (f64, f64), q: (f64, f64)) -> bool {
    let ring = 48.0 * V;
    let (dx, dz) = crate::pose::wrapped_delta(p.0, p.1, q.0, q.1, ring);
    (dx * dx + dz * dz).sqrt() <= 1.0
}

/// **No colonist founded or placed: the patrol is the one it would be with the colonist on
/// no list.** Carrion (only the colonist's food among this hunter's prey) lies inside the
/// scan. Hunting the colonist or not, the patrol makes the same choice at every tick (a drawn
/// walk, not the carrion each time).
#[test]
fn an_unheld_colonist_lineage_leaves_the_patrol_as_if_it_were_on_no_list() {
    let world = clock_off(15);
    let mut flora = Flora::new(FloraConfig::default());
    let food = (7.0, LANE_Z);
    carrion_patch(&mut flora, food.0, food.1);
    let mut fauna = Fauna::new(patrol_config());
    let lj = patroller(&mut fauna, &world, 3.5);
    let h = grazer_and_colonist(&fauna, true);
    let with = picks(&mut fauna, &world, &flora, lj, &h, 24);
    let h = grazer_and_colonist(&fauna, false);
    let without = picks(&mut fauna, &world, &flora, lj, &h, 24);
    assert_eq!(with, without, "an unheld colonist on the list changes no patrol choice");
    // With no lineage's food in the scan every choice is a drawn walk, not the carrion.
    assert!(!with.iter().all(|(p, _)| near(*p, food)), "it is not drawn to the colonist's carrion: {with:?}");
}

/// **The same, through whole ticks**: two worlds alike but for the colonist on the
/// lanternjaw's list or not, its list otherwise only the frondgrazer (so no other lineage on it
/// eats the colonist's carrion, and the comparison can tell). It patrols on its own heuristic
/// with carrion inside its scan; its pose and patrol face are the same at every tick.
#[test]
fn ticks_of_patrol_are_the_same_whether_or_not_an_absent_colonist_is_prey() {
    let run = |colonist: bool| {
        let world = clock_off(15);
        let mut flora = Flora::new(FloraConfig::default());
        carrion_patch(&mut flora, 7.0, LANE_Z);
        let mut config = patrol_config();
        let h = config.founders[LJ.index()].hunter.as_mut().expect("a hunter");
        h.prey = [false; Founder::COUNT];
        h.prey[Founder::Browser.index()] = true;
        h.prey[COL.index()] = colonist;
        let mut fauna = Fauna::new(config);
        let lj = patroller(&mut fauna, &world, 3.5);
        let mut trace = Vec::new();
        for _ in 0..150 {
            fauna.step_with(&world, &mut flora, 1);
            let a = animal(&fauna, lj);
            trace.push((a.pose.x, a.pose.z, a.pose.heading_rad, a.hunt.patch_face));
        }
        trace
    };
    let (a, b) = (run(true), run(false));
    for (t, (x, y)) in a.iter().zip(&b).enumerate() {
        assert_eq!(x, y, "tick {t}: the patrol differs with an absent colonist on the list");
    }
}

/// **One colonist placed (anywhere): its foods are a reason to patrol.** The same scan as
/// above with a colonist standing far off: hunting it, the patrol walks to the carrion at
/// every choice; not hunting it (the grazer alone, which eats no carrion), its choices are
/// drawn walks.
#[test]
fn a_placed_colonist_brings_its_foods_into_the_patrol() {
    let world = clock_off(15);
    let mut flora = Flora::new(FloraConfig::default());
    let food = (7.0, LANE_Z);
    carrion_patch(&mut flora, food.0, food.1);
    let mut fauna = Fauna::new(patrol_config());
    let lj = patroller(&mut fauna, &world, 3.5);
    let colonist = introduce(&mut fauna, &world, COL, StartingStores::FULL);
    place(&mut fauna, colonist, 10.5, 2.5, EAST);
    let h = grazer_and_colonist(&fauna, true);
    let with = picks(&mut fauna, &world, &flora, lj, &h, 8);
    let h = grazer_and_colonist(&fauna, false);
    let without = picks(&mut fauna, &world, &flora, lj, &h, 8);
    assert!(with.iter().all(|(p, _)| near(*p, food)), "with a colonist present it patrols to its carrion: {with:?}");
    assert!(!without.iter().all(|(p, _)| near(*p, food)), "without the colonist on the list its picks are drawn walks: {without:?}");
}

// ------------------------------------------------------------------ hand reach

/// A soil plain (`y = 1..=2`, support `y = 2`) `width` × 20 × 8 with the clock held at noon
/// (fruit grows; the world is never stepped, so it stays noon).
fn noon_plain(width: u32) -> World {
    let mut w = World::empty(VoxelConfig {
        width,
        height: 20,
        depth: 8,
        voxel_m: V,
        seed: 7,
        day: DayClock { start_hour: 12.0, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..8 {
        for x in 0..i64::from(width) {
            for y in 1..=SURFACE_Y {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    assert!(w.life_daylight() > 0.5, "fixture: noon");
    w
}

/// Lanternberries that hang fruit fast and keep it (explicit, so no default is read).
fn fruit_flora() -> FloraConfig {
    let mut c = FloraConfig::default();
    c.lanternberry.fruit_per_s = 1e-3;
    c.lanternberry.fruit_cap = 2e-3;
    c.lanternberry.fruit_drop_s = 1e9;
    c.lanternberry.propagule_rate = 0.0;
    c.lanternberry.flower_s = 0.0;
    c.lanternberry.fruit_rest_s = 0.0;
    c
}

/// A full-grown lanternberry on `(x, z)`, given daylight ticks to hang fruit; its site.
fn fruiting(flora: &mut Flora, world: &mut World, x: i64, z: u32, ticks: usize) -> Site {
    let wood = flora.config().species(Plant::Lanternberry).wood_max;
    assert!(flora.apply(world, FloraCommand::Seed { x, z, species: Plant::Lanternberry, wood }));
    let site = flora.view().stands.iter().find(|s| i64::from(s.site.x) == x && s.site.z == z).expect("the stand").site;
    for _ in 0..ticks {
        flora.step(world);
    }
    assert!(stand_fruit(flora, site) > 0.0, "fixture: the stand hangs fruit");
    site
}

fn stand_fruit(flora: &Flora, site: Site) -> f64 {
    flora.view().stand_at(site).expect("the stand").fruit
}

/// The furthest column east of the trunk any foliage cell of the stand's crown takes
/// (the crown's cells are the discs of its foliage layers), and the vertical gap from a point
/// at height `y_m` to the nearest foliage layer's cell.
fn crown_east_span_and_dy(flora: &Flora, site: Site, y_m: f64) -> (i64, f64) {
    let fv = flora.view();
    let stand = *fv.stand_at(site).expect("the stand");
    let layers: Vec<_> = fv.profile_layers(&stand).into_iter().filter(|l| l.kind.bears_foliage() && l.stock > 0.0).collect();
    assert!(!layers.is_empty(), "fixture: a crown in leaf");
    let span = layers.iter().map(|l| l.radius_v.floor() as i64).max().unwrap();
    let dy = layers
        .iter()
        .map(|l| {
            let (lo, hi) = (l.cell as f64 * V, (l.cell + 1) as f64 * V);
            (lo - y_m).max(0.0).max(y_m - hi)
        })
        .fold(f64::INFINITY, f64::min);
    (span, dy)
}

/// A colonist standing still with its hands set to feed, centred at `(x_m, z_m)` on the
/// plain; its id.
fn picker_at(fauna: &mut Fauna, world: &World, x_m: f64, z_m: f64) -> u64 {
    let id = introduce(fauna, world, COL, HUNGRY);
    {
        let mut a = fauna.body_mut(id);
        a.pose = Pose { x: x_m, z: z_m, heading_rad: EAST, y_m: SURFACE_M };
        a.site = Site { x: (x_m / V).floor() as u32, y: SURFACE_Y, z: (z_m / V).floor() as u32 };
    }
    assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed: 1.0 }]))));
    id
}

/// The colonist's hand reach and body radius, grown, from the config: `(reach, r, h)`.
fn hands(fauna: &Fauna) -> (f64, f64, f64) {
    let phys = fauna.config.founder(COL);
    let g = phys.body_at(phys.core.body_max);
    (g.footprint_radius() + g.mouth_reach_m, g.footprint_radius(), g.height_m)
}

/// What one stand loses to fauna over `ticks`, and the colonist lineage's booked fruit.
fn feed_for(fauna: &mut Fauna, world: &World, flora: &mut Flora, site: Site, ticks: usize) -> (f64, f64) {
    let before = stand_fruit(flora, site);
    let booked = fauna.ledger.eaten_by_founder_food[COL.index()][Food::Fruit.index()];
    for _ in 0..ticks {
        fauna.step_with(world, flora, 1);
    }
    (before - stand_fruit(flora, site), fauna.ledger.eaten_by_founder_food[COL.index()][Food::Fruit.index()] - booked)
}

/// Where a colonist east of the trunk at `site` stands for its mouth to be `gap` metres
/// (horizontally) from the crown's easternmost foliage cell, on the trunk's row.
fn east_of_crown(flora: &Flora, fauna: &Fauna, site: Site, gap: f64) -> (f64, f64) {
    let (_, _, h) = hands(fauna);
    let (span, _) = crown_east_span_and_dy(flora, site, SURFACE_M + 0.5 * h);
    let edge = (f64::from(site.x) + 1.0 + span as f64) * V;
    (edge + gap, (f64::from(site.z) + 0.5) * V)
}

/// **Within reach it picks, and the books close**: just inside its reach of the crown's
/// nearest cell it takes fruit; what the stand lost is exactly what the colonist lineage
/// booked, and both layers' ledgers close.
#[test]
fn a_colonist_picks_fruit_inside_its_reach_and_the_books_close() {
    let mut world = noon_plain(24);
    let mut flora = Flora::new(fruit_flora());
    let site = fruiting(&mut flora, &mut world, 8, 4, 60);
    let mut fauna = Fauna::new(FaunaConfig::default());
    let (reach, _, h) = hands(&fauna);
    let (_, dy) = crown_east_span_and_dy(&flora, site, SURFACE_M + 0.5 * h);
    assert!(dy < reach - 0.05, "fixture: the crown is level with its hands (dy {dy}, reach {reach})");
    let gap = ((reach - 0.03).powi(2) - dy * dy).sqrt();
    let (x, z) = east_of_crown(&flora, &fauna, site, gap);
    picker_at(&mut fauna, &world, x, z);
    let flora_before = flora.view().organic();
    let (lost, booked) = feed_for(&mut fauna, &world, &mut flora, site, 60);
    assert!(lost > 0.0, "inside its reach it picks fruit");
    assert!((lost - booked).abs() <= 1e-12 * lost.max(1e-9), "the stand lost {lost}, the colonist booked {booked}");
    assert_closes(&fauna, "after the pick");
    let fv = flora.view();
    for (got, want, what) in [(fv.organic(), fv.ledger.expected_organic(), "organic"), (fv.mineral(), fv.ledger.expected_mineral(), "mineral")] {
        assert!((got - want).abs() <= 1e-9 * got.abs().max(1.0), "flora {what}: {got} against {want}");
    }
    let l = &fauna.ledger;
    let net = l.eaten_organic_in - l.deposited_organic_out;
    assert!(((flora_before - fv.organic()) - net).abs() <= 1e-12 * net.abs().max(1.0), "what the plants lost is what the animals took");
}

/// **Beyond reach it takes nothing**: the same colonist a few centimetres outside its reach
/// of the crown's nearest cell leaves the fruit where it is.
#[test]
fn a_colonist_takes_no_fruit_beyond_its_reach() {
    let mut world = noon_plain(24);
    let mut flora = Flora::new(fruit_flora());
    let site = fruiting(&mut flora, &mut world, 8, 4, 60);
    let mut fauna = Fauna::new(FaunaConfig::default());
    let (reach, _, h) = hands(&fauna);
    let (_, dy) = crown_east_span_and_dy(&flora, site, SURFACE_M + 0.5 * h);
    let gap = ((reach + 0.03).powi(2) - dy * dy).max(0.0).sqrt();
    let (x, z) = east_of_crown(&flora, &fauna, site, gap);
    picker_at(&mut fauna, &world, x, z);
    let (lost, booked) = feed_for(&mut fauna, &world, &mut flora, site, 60);
    assert_eq!(lost, 0.0, "3 cm past its reach it picks nothing");
    assert_eq!(booked, 0.0);
}

/// **Not out of rock**: a wall of rock fills every column east of the trunk that its crown
/// reaches, from the ground to above the crown, before the stand is seeded and grows beside
/// it; a colonist stands against the wall's far face. With the wall cut away, from the same spot, its hands reach the crown's edge cells
/// and it picks (the case can tell); with the wall there, those cells are inside rock and it
/// picks nothing.
#[test]
fn a_colonist_does_not_pick_fruit_through_rock() {
    // The crown's east span, read off an unwalled stand of the same kind (the wall's width).
    let span = {
        let mut world = noon_plain(24);
        let mut flora = Flora::new(fruit_flora());
        let site = fruiting(&mut flora, &mut world, 8, 4, 60);
        let h = hands(&Fauna::new(FaunaConfig::default())).2;
        crown_east_span_and_dy(&flora, site, SURFACE_M + 0.5 * h).0
    };
    assert!(span >= 1, "fixture: a crown wider than its trunk's column (span {span})");
    let pick = |wall: bool| {
        let mut world = noon_plain(24);
        // The wall stands first; the stand is seeded and grows beside it, by the plants' rules.
        if wall {
            for z in 0..8 {
                for x in 9..=8 + span {
                    for y in SURFACE_Y + 1..=SURFACE_Y + 12 {
                        world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Rock });
                    }
                }
            }
        }
        let mut flora = Flora::new(fruit_flora());
        let site = fruiting(&mut flora, &mut world, 8, 4, 60);
        let mut fauna = Fauna::new(FaunaConfig::default());
        let r = hands(&fauna).1;
        let far_face = (f64::from(site.x) + 1.0 + span as f64) * V;
        picker_at(&mut fauna, &world, far_face + r + 1e-3, (f64::from(site.z) + 0.5) * V);
        feed_for(&mut fauna, &world, &mut flora, site, 60).0
    };
    assert!(pick(false) > 0.0, "fixture: without the wall it reaches the crown from there");
    assert_eq!(pick(true), 0.0, "with rock {span} cells thick between, it picks nothing out of it");
}

/// A perched seedporter uses the same blocked reach, with an open-wall control.
#[test]
fn a_seedporter_perched_behind_rock_takes_no_fruit() {
    // The crown's east span, read off an unwalled stand of the same kind (the wall's width).
    let span = {
        let mut world = noon_plain(24);
        let mut flora = Flora::new(fruit_flora());
        let site = fruiting(&mut flora, &mut world, 8, 4, 60);
        let h = hands(&Fauna::new(FaunaConfig::default())).2;
        crown_east_span_and_dy(&flora, site, SURFACE_M + 0.5 * h).0
    };
    assert!(
        span >= 1,
        "fixture: a crown wider than its trunk's column (span {span})"
    );
    let pick = |wall: bool| {
        let mut world = noon_plain(24);
        // The wall stands first; the stand is seeded and grows beside it, by the plants' rules.
        if wall {
            for z in 0..8 {
                for x in 9..=8 + span {
                    for y in SURFACE_Y + 1..=SURFACE_Y + 12 {
                        world.apply(WorldCommand::SetMaterial {
                            x,
                            y,
                            z,
                            material: Material::Rock,
                        });
                    }
                }
            }
        }
        let mut flora = Flora::new(fruit_flora());
        let site = fruiting(&mut flora, &mut world, 8, 4, 60);
        let mut config = FaunaConfig::default();
        config.founders[SP.index()].active = Activity::Always;
        let mut fauna = Fauna::new(config);
        let phys = *fauna.config.founder(SP);
        let g = phys.body_at(phys.core.body_max);
        let r = g.footprint_radius();
        let far_face = (f64::from(site.x) + 1.0 + span as f64) * V;
        let id = introduce(&mut fauna, &world, SP, HUNGRY);
        let cell = flora
            .view()
            .layers_at(site)
            .find(|l| l.foliage_index.is_some())
            .unwrap()
            .cell;
        {
            let mut a = fauna.body_mut(id);
            a.pose = Pose {
                x: far_face + r + 1e-3,
                z: (f64::from(site.z) + 0.5) * V,
                y_m: (cell + 1) as f64 * V,
                heading_rad: EAST,
            };
            a.mobility.mode = crate::MobilityMode::Perched;
            a.mobility.falling = false;
            a.mobility.perch = Some(crate::Perch {
                kind: crate::PerchKind::CrownTop,
                anchor: crate::PerchAnchor::Stand { site, layer: 0 },
            });
        }
        assert!(fauna.set_controller(
            id,
            Box::new(Scripted::new(vec![Actions {
                forward: 0.0,
                turn: 0.0,
                feed: 1.0
            }]))
        ));
        let before = stand_fruit(&flora, site);
        for _ in 0..60 {
            fauna.step_with(&world, &mut flora, 1);
        }
        before - stand_fruit(&flora, site)
    };
    assert!(
        pick(false) > 0.0,
        "fixture: without the wall it reaches the crown from there"
    );
    assert_eq!(
        pick(true),
        0.0,
        "with rock {span} cells thick between, it picks nothing out of it"
    );
}

/// **One crown, two eaters, one tick**: a colonist at the crown's edge and a seedporter
/// perched in it, both feeding, on a crop smaller than one bite. The stand never goes below
/// zero, the fruit booked eaten across the layer is exactly what the stand lost (nothing taken
/// twice), the colonist's share is part of it, and the ledgers close.
#[test]
fn a_colonist_and_a_seedporter_never_book_the_same_fruit_twice() {
    for threads in [1, 2] {
        let mut world = noon_plain(24);
        let mut flora = Flora::new(fruit_flora());
        let site = fruiting(&mut flora, &mut world, 8, 4, 2);
        let crop = stand_fruit(&flora, site);
        let mut config = FaunaConfig::default();
        config.founders[SP.index()].active = Activity::Always;
        let mut fauna = Fauna::new(config);
        let (reach, _, h) = hands(&fauna);
        let (_, dy) = crown_east_span_and_dy(&flora, site, SURFACE_M + 0.5 * h);
        let (x, z) = east_of_crown(&flora, &fauna, site, ((reach - 0.03).powi(2) - dy * dy).sqrt());
        picker_at(&mut fauna, &world, x, z);
        let top = {
            let fv = flora.view();
            let top = fv.layers_at(site).filter(|l| l.foliage_index.is_some()).map(|l| l.cell).max().expect("a crown");
            (top + 1) as f64 * V
        };
        let (sx, sz) = ((f64::from(site.x) + 0.5) * V, (f64::from(site.z) + 0.5) * V);
        assert!(fauna.apply(&world, Command::IntroduceAloft { pose: Pose { x: sx, z: sz, heading_rad: EAST, y_m: top }, founder: SP, stores: HUNGRY }));
        let sp = fauna.animals().last().unwrap().id;
        assert!(fauna.set_controller(sp, Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed: 1.0 }]))));
        let eaten_before = fauna.ledger.eaten_by_food[Food::Fruit.index()];
        let mut lowest = crop;
        for _ in 0..60 {
            fauna.step_with(&world, &mut flora, threads);
            lowest = lowest.min(stand_fruit(&flora, site));
        }
        assert!(lowest >= 0.0, "threads {threads}: the stand's fruit never goes negative ({lowest})");
        let lost = crop - stand_fruit(&flora, site);
        let eaten = fauna.ledger.eaten_by_food[Food::Fruit.index()] - eaten_before;
        let colonist = fauna.ledger.eaten_by_founder_food[COL.index()][Food::Fruit.index()];
        assert!(lost > 0.0, "threads {threads}: fixture: the crop is eaten");
        assert!((eaten - lost).abs() <= 1e-12 * crop, "threads {threads}: booked {eaten}, the stand lost {lost}");
        assert!(colonist <= eaten + 1e-15, "threads {threads}: the colonist's share {colonist} is part of the {eaten} eaten");
        assert_closes(&fauna, "two eaters at one crown");
    }
}

// ------------------------------------------------------------------ breeding

/// A config under which a colonist pair, grown and full, comes into breeding within a few
/// ticks by every rule but the switch: a hold of one tick, no surplus floor, a short live
/// gestation, no season, a small package. Explicit numbers, not the lineage's.
fn eager_breeders(breeds: bool) -> FaunaConfig {
    let mut c = crate::rhythm::fixed_config();
    let core = &mut c.founders[COL.index()].core;
    core.birth_cost = core.body_min;
    core.birth_body = 0.5 * core.body_max;
    let r = &mut core.reproduction;
    r.mode = crate::BirthMode::Gestation;
    r.surplus_hold_s = 0.0;
    r.surplus_share = 0.0;
    r.surplus_floor = 0.0;
    r.gestation_s = 1.0;
    r.birth_interval_s = 1.0;
    r.litters_per_year = 0;
    r.breeds = breeds;
    c
}

/// **The switch off, it never conceives**: two grown, full colonists side by side under the
/// eager rule, 200 ticks: no gestation opened, no birth, no body of the lineage but the two,
/// and neither ever counted eligible. With the switch on, the same pair does conceive.
#[test]
fn a_well_fed_colonist_pair_never_conceives_with_breeding_off() {
    let run = |breeds: bool| {
        let world = clock_off(3);
        let mut flora = Flora::new(FloraConfig::default());
        let mut fauna = Fauna::new(eager_breeders(breeds));
        let a = introduce(&mut fauna, &world, COL, StartingStores::FULL);
        place(&mut fauna, a, 4.0, LANE_Z, EAST);
        let b = introduce(&mut fauna, &world, COL, StartingStores::FULL);
        place(&mut fauna, b, 4.6, LANE_Z, EAST);
        let births = fauna.ledger.births;
        let mut ever_eligible = false;
        for _ in 0..200 {
            fauna.step_with(&world, &mut flora, 1);
            ever_eligible |= fauna.animals().iter().any(|x| x.founder == Some(COL) && (x.reproduction.eligible_now || x.reproduction.surplus_ticks > 0));
        }
        let colonists = fauna.animals().iter().filter(|x| x.founder == Some(COL)).count();
        (fauna.ledger.gestations_opened, fauna.ledger.births - births, colonists, ever_eligible)
    };
    let (opened, born, n, eligible) = run(false);
    assert_eq!((opened, born, n, eligible), (0, 0, 2, false), "breeding off: nothing opened, born or eligible");
    let (opened_on, _, _, eligible_on) = run(true);
    assert!(eligible_on && opened_on > 0, "the case can tell: with the switch on the pair conceives ({opened_on} opened)");
}

// ------------------------------------------------------------------ prey by size

/// **In a hunter's window a colonist is prey exactly when a frondgrazer of the same window
/// size is.** For the Veilhound and the lanternjaw, with the two lineages' own table rows made
/// alike (weight, young-only and ashore-only are knobs of the table, not of the rule), a
/// colonist and a frondgrazer are set to window sizes just inside and just outside a window
/// both lineages' sizes span (the pack seam's summed window, `is_prey_in_window`): the
/// verdicts agree, and flip at the edge.
#[test]
fn a_colonist_is_prey_by_the_size_window_as_a_frondgrazer_is() {
    for hf in [Founder::Chorister, LJ] {
        let mut config = crate::rhythm::fixed_config();
        let h = config.founders[hf.index()].hunter.as_mut().expect("a hunter");
        assert!(h.hunts(COL) && h.hunts(Founder::Browser), "{hf:?}: fixture: both on the list");
        for f in [COL, Founder::Browser] {
            h.prey_weight[f.index()] = 1.0;
            h.prey_juveniles_only[f.index()] = false;
            h.prey_ashore_only[f.index()] = false;
        }
        let world = clock_off(4);
        let mut fauna = Fauna::new(config);
        let hunter_id = introduce(&mut fauna, &world, hf, StartingStores::FULL);
        let colonist = introduce(&mut fauna, &world, COL, StartingStores::FULL);
        let grazer = introduce(&mut fauna, &world, Founder::Browser, StartingStores::FULL);
        let cfg = fauna.config.clone();
        let hb = animal(&fauna, hunter_id);
        let ratio = cfg.founder(hf).hunter.unwrap().prey_max_ratio;
        let (cb, gb) = (animal(&fauna, colonist), animal(&fauna, grazer));
        let ws = |base: crate::Animal, body: f64| crate::predation::window_size(&cfg, &crate::Animal { body, ..base });
        let range = |f: Founder, base: crate::Animal| (ws(base, cfg.founder(f).core.body_min), ws(base, cfg.founder(f).core.body_max));
        let ((c0, c1), (g0, g1)) = (range(COL, cb), range(Founder::Browser, gb));
        let (lo, hi) = (c0.max(g0), c1.min(g1));
        assert!(lo < hi, "{hf:?}: fixture: the two lineages share window sizes");
        // A window (the pack seam's summed body, or one hunter's) in the middle of that range.
        let window = 0.5 * (lo + hi);
        let window_body = window / ratio;
        // The body of lineage `f` whose window size is `target` (its size is monotone in its
        // body: bisect over [body_min, body_max]).
        let body_at = |f: Founder, base: crate::Animal, target: f64| {
            let (mut a, mut b) = (cfg.founder(f).core.body_min, cfg.founder(f).core.body_max);
            for _ in 0..80 {
                let mid = 0.5 * (a + b);
                if ws(base, mid) < target { a = mid } else { b = mid }
            }
            crate::Animal { body: 0.5 * (a + b), ..base }
        };
        let mut flips = 0;
        for k in [0.9, 0.99, 1.01, 1.1] {
            let target = k * window;
            if !(lo..=hi).contains(&target) {
                continue;
            }
            let (c, g) = (body_at(COL, cb, target), body_at(Founder::Browser, gb, target));
            let (pc, pg) = (crate::predation::is_prey_in_window(&cfg, &hb, &c, window_body), crate::predation::is_prey_in_window(&cfg, &hb, &g, window_body));
            assert_eq!(pc, pg, "{hf:?} at {k} × the window: colonist {pc}, frondgrazer {pg}");
            assert_eq!(pc, k < 1.0, "{hf:?} at {k} × the window: inside is prey, outside is not");
            flips += 1;
        }
        assert!(flips >= 2, "{hf:?}: fixture: at least one size each side of the edge was comparable");
    }
}
