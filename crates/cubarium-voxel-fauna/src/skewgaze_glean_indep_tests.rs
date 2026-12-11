//! **SKEWGAZE-GLEAN, independent tests** (`design/fauna.md`, the skewgaze and the rimling): a
//! hungry skewgaze perched on leaves gleans a settled pod below it, one head per catch cooldown,
//! gives up on a pod it does not close on, and books each catch like any other. These sit beside
//! `skewgaze_glean_tests.rs` at its gaps: the catch through whole fauna steps on a real crown
//! (the claim taken, booked once, the pod short exactly the heads taken, the bird still on its
//! perch), a vine-face perch and a bare-face perch, the pod in glean reach chosen over a nearer
//! one out of it, a pod above the bird, and a bird that keeps closing on a pod past the give-up
//! time.
//!
//! Expectations come from the requirement and the knobs; geometry is placed at stated shares of
//! `bill_reach_m` and `glean_depth_m`; the catch cooldown and the rimling's clocks are explicit
//! test settings. Runs are bounded (at most a few hundred ticks).

use crate::pods::{AgeBin, CAUGHT_HUNTER, PodBins, PodState, RimlingPod, Trip};
use crate::skewgaze::steer_own;
use crate::{Actions, Animal, Command, Fauna, FaunaConfig, Food, Founder, MobilityMode, Perch, PerchAnchor, PerchKind, Pose, Scripted, StartingStores, Steer};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, Topology, World};
use cubarium_voxel_flora::{Command as FloraCommand, Face, FaceDir, Flora, FloraConfig, Site, Species as Plant, Taken};

const V: f64 = 0.25;
const SG: Founder = Founder::Skewgaze;
const SETTLED_ON_1: PodState = PodState::Settled { host: crate::larva::LarvaHost::Stand(1) };

// ------------------------------------------------------------------ fixtures

/// A 16 m soil torus at 0.25 m, the day clock off (full daylight), damp enough for plants.
fn plain() -> World {
    let mut w = World::empty(VoxelConfig {
        width: 64,
        height: 64,
        depth: 64,
        voxel_m: V,
        topology: Topology::Torus,
        seed: 31,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    let c = w.config().clone();
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * c.voxel_volume();
    let fc = m.field_capacity(Material::Soil);
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            for y in 1..=2 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// The default config with an explicit catch cooldown and the rimling's own clocks held still
/// (no deaths, no laying, no lift), so a pod's heads change only by catches.
fn config(cooldown_s: f64) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.skewgaze.catch_cooldown_s = cooldown_s;
    c.rimling.death_per_s = 0.0;
    c.rimling.lay_every_s = 1e9;
    c.rimling.lift_leaf_s = 0.0;
    c.rimling.hop_s = 1e9;
    c
}

fn body(fauna: &Fauna, id: u64) -> Animal {
    *fauna.animals().iter().find(|a| a.id == id).expect("the body")
}

/// A skewgaze placed aloft with its feet at `feet`; its id.
fn bird(fauna: &mut Fauna, world: &World, feet: (f64, f64, f64)) -> u64 {
    let pose = Pose { x: feet.0, y_m: feet.1, z: feet.2, heading_rad: 0.0 };
    assert!(fauna.apply(world, Command::IntroduceAloft { pose, founder: SG, stores: StartingStores::FULL }), "fixture: a skewgaze placed");
    fauna.view().ledger.births - 1
}

/// Hungry (eating latch on), not starving, ready to catch, perched as `perch` (`None`: aloft).
fn hungry_on(fauna: &mut Fauna, id: u64, feet: (f64, f64, f64), perch: Option<Perch>) {
    let mut b = fauna.body_mut(id);
    b.pose = Pose { x: feet.0, y_m: feet.1, z: feet.2, heading_rad: 0.0 };
    b.eating = true;
    b.emergency = false;
    b.nesting.catch_tick = None;
    b.mobility.mode = if perch.is_some() { MobilityMode::Perched } else { MobilityMode::Fly };
    b.mobility.perch = perch;
}

fn mouth(fauna: &Fauna, id: u64) -> (f64, f64, f64) {
    let a = body(fauna, id);
    let h = crate::body_of(fauna.config(), &a).expect("a body plan").height_m;
    (a.pose.x, a.pose.y_m + 0.5 * h, a.pose.z)
}

fn dist(a: (f64, f64, f64), b: (f64, f64, f64)) -> f64 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2) + (a.2 - b.2).powi(2)).sqrt()
}

/// A pod of `count` heads at `pos` in `state`, its host's site `site`; its id.
fn pod(fauna: &mut Fauna, count: u32, pos: (f64, f64, f64), state: PodState, site: Option<Site>) -> u64 {
    let n = f64::from(count);
    let p = RimlingPod {
        id: 0,
        pos: [pos.0, pos.1, pos.2],
        prev_pos: [pos.0, pos.1, pos.2],
        state,
        count,
        body: n * 2.0e-4,
        reserve: n * 0.6e-4,
        mineral: n * 1.5e-5,
        energy: n * 5.0e-3,
        ages: vec![AgeBin { count, born_s: 0.0 }],
        unfed_s: 0.0,
        lay_s: 0.0,
        dose: 0.0,
        trip: Trip { site, ..Trip::default() },
    };
    let l = fauna.ledger_mut();
    l.introduced_organic_in += p.body + p.reserve;
    l.introduced_mineral_in += p.mineral;
    l.introduced_energy_in += p.energy;
    fauna.pods_mut().add(p).expect("fixture: a pod")
}

/// Body `id`'s decision by day on a freshly frozen view, and the pods it claimed (cleared).
fn decide(fauna: &mut Fauna, world: &World, flora: &Flora, id: u64) -> (Option<Steer>, Vec<u64>) {
    let view = world.view();
    let bins = PodBins::build(fauna.pods(), view.config.wrap_m(), 2.0, fauna.tick());
    fauna.core_mut().pod_bins = bins;
    let cfg = fauna.config().clone();
    let tick = fauna.tick();
    let maps = crate::nesting::claim_maps(&view, &cfg, fauna.animals().iter(), tick);
    fauna.core_mut().claims = maps;
    let fv = flora.view();
    let out = crate::own::Own::run_id(fauna, id, |o| steer_own(o, &view, &fv, 1.0)).expect("the body decides");
    let claims = fauna.core().pod_catches.iter().map(|c| c.pod).collect();
    fauna.core_mut().pod_catches.clear();
    (out.map(|o| o.2), claims)
}

fn ticks(s: f64) -> u64 {
    cubarium_voxel::ticks_at_least_one(s.max(DT))
}

/// A decision-only scene: air over the plain, no plants (the rule reads the perch's kind).
fn bare() -> (World, Flora, Fauna) {
    let world = plain();
    let flora = Flora::new(FloraConfig { groundcover_field: false, ..FloraConfig::default() });
    let mut fauna = Fauna::new(FaunaConfig::default());
    fauna.set_births_enabled(false);
    (world, flora, fauna)
}

// ------------------------------------------------------------------ through the fauna's step

/// **Requirements 1 and 4 through whole steps**: a hungry skewgaze landed on a real bloomcrown's
/// crown top, with a settled pod on that stand within half its bill reach on the plane and half
/// the glean depth below its feet (out of its bill's 3D reach), gleans it. From its first catch,
/// two and a half cooldowns of steps give exactly two more; it stays perched throughout; the pod
/// is short exactly the heads caught; each head is booked once in the rimling's books (the
/// count the census's `rimling_caught_skewgaze` reads, and the hunters' heads), and eaten.
#[test]
fn a_perched_skewgaze_gleans_one_head_per_cooldown_through_the_step_and_books_each_once() {
    let cooldown_s = 1.0;
    let world = plain();
    let mut flora = Flora::new(FloraConfig { groundcover_field: false, ..FloraConfig::default() });
    let wood = flora.config().species(Plant::Bloomcrown).wood_max;
    assert!(flora.apply(&world, FloraCommand::Seed { x: 32, z: 32, species: Plant::Bloomcrown, wood }), "fixture: a bloomcrown");
    let stand = *flora.view().stands.iter().find(|s| s.species == Plant::Bloomcrown).expect("the stand");
    let crown = flora
        .view()
        .layers_at(stand.site)
        .filter(|l| l.foliage_index.is_some())
        .max_by_key(|l| l.cell)
        .expect("fixture: a crown");
    let top = (crown.cell + 1) as f64 * V;
    let mut fauna = Fauna::new(config(cooldown_s));
    fauna.set_births_enabled(false);
    let t = fauna.config().skewgaze;
    let (cx, cz) = (32.5 * V, 32.5 * V);
    let b = bird(&mut fauna, &world, (cx, top + 0.5, cz));
    // Land it on the crown: not hungry (its own steering stays out), a script at full down-lift.
    // Its stomach sits between the highest the eating latch can start at and the full event, so
    // the latch stays off while it lands.
    let gut = fauna.config().founder(SG).gut;
    let k = gut.capacity(body(&fauna, b).body);
    let held = (gut.full_tolerance - 0.5 * gut.refill_gap) * k;
    assert!(gut.refill_gap > 0.0 && held > gut.s_start(1.0) * k, "fixture: a band where the latch holds");
    {
        let l = fauna.ledger_mut();
        l.introduced_organic_in += held;
        l.introduced_mineral_in += 0.01 * held;
        l.introduced_energy_in += 17.0 * held;
    }
    {
        let mut a = fauna.body_mut(b);
        a.eating = false;
        a.emergency = false;
        a.stomach.pools[Food::Fruit.index()] = Taken { organic: held, mineral: 0.01 * held, energy: 17.0 * held };
    }
    assert!(fauna.set_controller(b, Box::new(Scripted::new(vec![Actions::REST]).lifting(-1.0))));
    let mut n = 0;
    while body(&fauna, b).mobility.mode != MobilityMode::Perched && n < 200 {
        fauna.step(&world, &mut flora);
        n += 1;
    }
    let landed = body(&fauna, b);
    assert_eq!(landed.mobility.perch.map(|p| p.kind), Some(PerchKind::CrownTop), "fixture: on the crown top in {n} ticks: {:?}", landed.mobility);
    assert!((landed.pose.y_m - top).abs() <= V / 2.0, "fixture: on the crown top {top}, not the ground: {}", landed.pose.y_m);
    assert!(fauna.set_controller(b, Box::new(Scripted::new(vec![Actions::REST]))));
    let on_top = landed.mobility.perch;
    let feet = (landed.pose.x, landed.pose.y_m, landed.pose.z);

    let at = (feet.0 + 0.5 * t.bill_reach_m, feet.1 - 0.5 * t.glean_depth_m, feet.2);
    let p = pod(&mut fauna, 20, at, PodState::Settled { host: crate::larva::LarvaHost::Stand(stand.id) }, Some(stand.site));
    assert!(dist(mouth(&fauna, b), at) > t.bill_reach_m, "fixture: out of the bill's 3D reach, so only a glean takes it");
    // Now empty its stomach (taken back out of the books): a hungry bird with room for every head.
    let fruit = std::mem::take(&mut fauna.body_mut(b).stomach.pools[Food::Fruit.index()]);
    {
        let l = fauna.ledger_mut();
        l.introduced_organic_in -= fruit.organic;
        l.introduced_mineral_in -= fruit.mineral;
        l.introduced_energy_in -= fruit.energy;
    }
    let head = fauna.pods().get(p).expect("the pod").organic() / 20.0;
    let room = gut.full_tolerance * k - body(&fauna, b).stomach.organic();
    assert!(room > 4.0 * head, "fixture: room for the heads before the full event ({room} vs a head {head})");
    {
        let mut a = fauna.body_mut(b);
        a.eating = true;
        a.emergency = false;
        a.nesting.catch_tick = None;
    }
    let heads = |f: &Fauna| f.pods().get(p).map_or(0, |q| q.count);
    let caught = |f: &Fauna| f.view().ledger.rimling.caught;
    let hunter_heads = |f: &Fauna| f.view().ledger.rimling.adults_caught[CAUGHT_HUNTER].heads;
    let larva = |f: &Fauna| body(f, b).stomach.pools[Food::Larva.index()].organic;
    let (c0, h0, k0, g0) = (caught(&fauna), hunter_heads(&fauna), heads(&fauna), larva(&fauna));

    let cooldown = ticks(cooldown_s);
    let mut waited = 0;
    while caught(&fauna) == c0 && waited < 3 * cooldown {
        fauna.step(&world, &mut flora);
        waited += 1;
    }
    assert_eq!(caught(&fauna), c0 + 1, "the first glean within {waited} ticks");
    for _ in 0..(2 * cooldown + cooldown / 2) {
        fauna.step(&world, &mut flora);
        let m = body(&fauna, b).mobility;
        assert_eq!((m.mode, m.perch), (MobilityMode::Perched, on_top), "it sits on its perch while gleaning");
    }
    let took = caught(&fauna) - c0;
    assert_eq!(took, 3, "one head a cooldown: the first and two more in two and a half cooldowns");
    assert_eq!(k0 - heads(&fauna), took as u32, "the pod is short exactly the heads caught");
    assert_eq!(hunter_heads(&fauna) - h0, took as f64, "the hunters' heads: once a catch");
    assert!(larva(&fauna) > g0, "the heads were eaten");
}

// ------------------------------------------------------------------ decisions

/// **Leaves, not any perch**: over the same settled pod (half the bill reach on the plane, half
/// the glean depth below, out of 3D reach), a bird on a vine face gleans it; one perched on a
/// bare face (a ledge or the ground) does not, and hunts it instead.
#[test]
fn a_vine_face_perch_gleans_and_a_bare_face_perch_does_not() {
    let (world, flora, mut fauna) = bare();
    let t = fauna.config().skewgaze;
    let feet = (8.0, 6.0, 8.0);
    let b = bird(&mut fauna, &world, feet);
    let at = (feet.0 + 0.5 * t.bill_reach_m, feet.1 - 0.5 * t.glean_depth_m, feet.2);
    let p = pod(&mut fauna, 5, at, SETTLED_ON_1, None);
    let vine = Perch { kind: PerchKind::VineFace, anchor: PerchAnchor::Vine(Face { x: 31, y: 23, z: 32, dir: FaceDir::PosX }) };
    let ledge = Perch { kind: PerchKind::Face, anchor: PerchAnchor::Face(Site { x: 32, y: 23, z: 32 }) };
    hungry_on(&mut fauna, b, feet, Some(vine));
    assert!(dist(mouth(&fauna, b), at) > t.bill_reach_m, "fixture: out of the bill's 3D reach");
    let (_, claims) = decide(&mut fauna, &world, &flora, b);
    assert_eq!(claims, vec![p], "on a vine face it gleans");
    hungry_on(&mut fauna, b, feet, Some(ledge));
    let (steer, claims) = decide(&mut fauna, &world, &flora, b);
    assert!(claims.is_empty(), "on a bare face it does not glean");
    assert_eq!(steer, Some(Steer::Search), "it hunts the pod instead");
}

/// **The pod in reach, from the right side**: on a crown top with two settled pods, one in glean
/// reach (half the bill reach on the plane, 0.8 of the glean depth below) and one nearer in 3D but
/// level with its mouth and beyond its bill reach on the plane, it takes the one in reach. A pod
/// as far *above* its mouth as the first is below is not gleaned.
#[test]
fn it_gleans_the_pod_in_reach_not_a_nearer_one_and_never_one_above() {
    let (world, flora, mut fauna) = bare();
    let t = fauna.config().skewgaze;
    let (reach, depth) = (t.bill_reach_m, t.glean_depth_m);
    let feet = (8.0, 6.0, 8.0);
    let crown = Perch { kind: PerchKind::CrownTop, anchor: PerchAnchor::Stand { site: Site { x: 32, y: 2, z: 32 }, layer: 0 } };
    let b = bird(&mut fauna, &world, feet);
    hungry_on(&mut fauna, b, feet, Some(crown));
    let m = mouth(&fauna, b);
    let below = (feet.0 + 0.5 * reach, feet.1 - 0.8 * depth, feet.2);
    let level = (m.0, m.1, m.2 + 1.1 * reach);
    assert!(dist(m, level) < dist(m, below) && dist(m, level) > reach, "fixture: the level pod is nearer, out of reach");
    let deep = pod(&mut fauna, 5, below, SETTLED_ON_1, None);
    let near = pod(&mut fauna, 5, level, SETTLED_ON_1, None);
    let (_, claims) = decide(&mut fauna, &world, &flora, b);
    assert_eq!(claims, vec![deep], "the pod in glean reach, not the nearer one ({near} not taken)");

    fauna.pods_mut().remove(deep).expect("the deep pod");
    fauna.pods_mut().remove(near).expect("the level pod");
    let above = (m.0 + 0.5 * reach, m.1 + (m.1 - below.1), m.2);
    pod(&mut fauna, 5, above, SETTLED_ON_1, None);
    hungry_on(&mut fauna, b, feet, Some(crown));
    let (_, claims) = decide(&mut fauna, &world, &flora, b);
    assert!(claims.is_empty(), "a pod above it is not gleaned");
}

/// **Closing on a pod is not giving up on it**: a hungry bird in the air with one pod 4 m off,
/// carried one and a half bill reaches nearer each half give-up time, hunts it for three give-up times;
/// held still at the same distance it skips it within the give-up time (with nothing else to
/// hunt it ranges on), and hunts it again once the skip has run.
#[test]
fn a_bird_closing_on_a_pod_keeps_hunting_it_and_one_that_stops_gives_it_up() {
    let (world, flora, mut fauna) = bare();
    let t = fauna.config().skewgaze;
    assert!(t.glean_give_up_s > 0.0 && t.glean_skip_s > 0.0, "fixture: both clocks run");
    let start = (4.0, 6.0, 8.0);
    let b = bird(&mut fauna, &world, start);
    hungry_on(&mut fauna, b, start, None);
    let m = mouth(&fauna, b);
    let target = (m.0 + 4.0, m.1, m.2);
    let p = pod(&mut fauna, 5, target, PodState::Flying { goal: None }, None);
    let give_up = ticks(t.glean_give_up_s);
    let step = (give_up / 2).max(1);
    let t0 = fauna.tick();
    let mut x = start.0;
    // Carried nearer by 1.5 bill reaches every `step` ticks, deciding every tick.
    for k in 1..=(3 * give_up) {
        fauna.tick = t0 + k;
        if k % step == 0 {
            x += 1.5 * t.bill_reach_m;
        }
        hungry_on(&mut fauna, b, (x, start.1, start.2), None);
        let (steer, claims) = decide(&mut fauna, &world, &flora, b);
        assert!(claims.is_empty(), "fixture: never in reach");
        assert_eq!(steer, Some(Steer::Search), "closing in, it hunts the pod at tick {k}");
        assert_eq!(body(&fauna, b).nesting.glean.map(|g| g.pod), Some(p), "its target at tick {k}");
    }
    // Held where it is.
    let t1 = fauna.tick();
    let mut gave_up = None;
    for k in 1..=(give_up + 2) {
        fauna.tick = t1 + k;
        hungry_on(&mut fauna, b, (x, start.1, start.2), None);
        let (steer, _) = decide(&mut fauna, &world, &flora, b);
        if steer != Some(Steer::Search) {
            gave_up = Some((k, steer));
            break;
        }
    }
    let (k, steer) = gave_up.expect("it gives up on a pod it no longer closes on");
    assert!(k <= give_up + 1, "within the give-up time ({k} ticks, give-up {give_up})");
    assert_eq!(steer, Some(Steer::Roam), "nothing else to hunt: it ranges on");
    let skip = ticks(t.glean_skip_s);
    fauna.tick = t1 + k + skip + 1;
    hungry_on(&mut fauna, b, (x, start.1, start.2), None);
    let (steer, _) = decide(&mut fauna, &world, &flora, b);
    assert_eq!(steer, Some(Steer::Search), "the skip has run: it hunts the pod again");
}
