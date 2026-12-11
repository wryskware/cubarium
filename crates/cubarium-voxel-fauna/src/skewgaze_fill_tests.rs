//! SKEWGAZE-FILL: a skewgaze feeding itself takes rimlings one head per handling time
//! (`catch_cooldown_s`) until the next head would not fit its stomach, then its meal ends and it
//! digests; it hunts again once a head fits; its stomach never passes the full event
//! (`full_tolerance · capacity`). A parent filling its bill for a hungry chick takes heads at the
//! same handling pace whatever its own stomach holds.
//!
//! Expectations come from the brief's rule, the knobs (handling time, bill reach, glean depth)
//! and the gut's capacity, on hand-built scenes; the rimling's own clocks are held still so a
//! pod's heads change only by catches. No shipped default is pinned: the handling time is read
//! from the config.

use crate::pods::{AgeBin, PodBins, PodState, RimlingPod, Trip};
use crate::skewgaze::steer_own;
use crate::{Actions, Animal, Command, Fauna, FaunaConfig, Food, Founder, MobilityMode, Perch, PerchAnchor, PerchKind, Pose, Scripted, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, Topology, World};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Site, Species as Plant, Taken};

const V: f64 = 0.25;
const SG: Founder = Founder::Skewgaze;

/// A 16 m soil torus at 0.25 m, the day clock off (full daylight), damp enough for plants.
fn plain() -> World {
    let mut w = World::empty(VoxelConfig {
        width: 64,
        height: 64,
        depth: 64,
        voxel_m: V,
        topology: Topology::Torus,
        seed: 13,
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

/// The default config with the rimling's own clocks held still (no deaths, laying or lift).
fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.rimling.death_per_s = 0.0;
    c.rimling.lay_every_s = 1e9;
    c.rimling.lift_leaf_s = 0.0;
    c.rimling.hop_s = 1e9;
    c
}

fn body(fauna: &Fauna, id: u64) -> Animal {
    *fauna.animals().iter().find(|a| a.id == id).expect("the body")
}

fn bird(fauna: &mut Fauna, world: &World, feet: (f64, f64, f64)) -> u64 {
    let pose = Pose { x: feet.0, y_m: feet.1, z: feet.2, heading_rad: 0.0 };
    assert!(fauna.apply(world, Command::IntroduceAloft { pose, founder: SG, stores: StartingStores::FULL }), "fixture: a skewgaze placed");
    fauna.view().ledger.births - 1
}

fn mouth(fauna: &Fauna, id: u64) -> (f64, f64, f64) {
    let a = body(fauna, id);
    let h = crate::body_of(fauna.config(), &a).expect("a body plan").height_m;
    (a.pose.x, a.pose.y_m + 0.5 * h, a.pose.z)
}

/// A pod of `count` heads at `pos` in `state`, booked as introduced; its id.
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

/// One head's organic matter of pod `id` (its share of the pod's organic).
fn head(fauna: &Fauna, id: u64) -> f64 {
    let q = fauna.pods().get(id).expect("the pod");
    q.organic() / f64::from(q.count)
}

fn ticks(s: f64) -> u64 {
    cubarium_voxel::ticks_at_least_one(s.max(DT))
}

/// Body `id`'s stomach holding `held` organic as fruit (the larva pool emptied), not booked: a
/// decision-only fixture.
fn hold(fauna: &mut Fauna, id: u64, held: f64) {
    let mut a = fauna.body_mut(id);
    a.stomach.pools[Food::Larva.index()] = Taken::default();
    a.stomach.pools[Food::Fruit.index()] = Taken { organic: held, mineral: 0.01 * held, energy: 17.0 * held };
}

/// Body `id`'s decision by day on a freshly frozen view, and its claims `(pod, for_nest)`
/// (cleared after).
fn decide(fauna: &mut Fauna, world: &World, flora: &Flora, id: u64) -> (Option<crate::Steer>, Vec<(u64, bool)>) {
    let view = world.view();
    let bins = PodBins::build(fauna.pods(), view.config.wrap_m(), 2.0, fauna.tick());
    fauna.core_mut().pod_bins = bins;
    let cfg = fauna.config().clone();
    let tick = fauna.tick();
    let maps = crate::nesting::claim_maps(&view, &cfg, fauna.animals().iter(), tick);
    fauna.core_mut().claims = maps;
    let fv = flora.view();
    let out = crate::own::Own::run_id(fauna, id, |o| steer_own(o, &view, &fv, 1.0)).expect("the body decides");
    let claims = fauna.core().pod_catches.iter().map(|c| (c.pod, c.for_nest)).collect();
    fauna.core_mut().pod_catches.clear();
    (out.map(|o| o.2), claims)
}

// ------------------------------------------------------------------ through the fauna's step

/// **It fills its stomach at the handling pace, then stops, never overfilling**: a hungry
/// skewgaze on a real bloomcrown's crown top, its stomach empty, over a settled pod it gleans
/// (half its bill reach off on the plane, half the glean depth below) holding far more heads
/// than its stomach takes. Through whole steps: every catch comes exactly one handling time after
/// the one before; it takes at least the heads that fit its empty stomach; its stomach never
/// passes `full_tolerance · capacity`; it stops when the next head would not fit, its eating
/// latch off (the meal ended); and while the latch stays off it takes no more.
#[test]
fn a_hungry_skewgaze_takes_a_head_a_handling_time_until_the_next_would_not_fit() {
    let world = plain();
    let mut flora = Flora::new(FloraConfig { groundcover_field: false, ..FloraConfig::default() });
    let wood = flora.config().species(Plant::Bloomcrown).wood_max;
    assert!(flora.apply(&world, FloraCommand::Seed { x: 32, z: 32, species: Plant::Bloomcrown, wood }), "fixture: a bloomcrown");
    let stand = *flora.view().stands.iter().find(|s| s.species == Plant::Bloomcrown).expect("the stand");
    let crown = flora.view().layers_at(stand.site).filter(|l| l.foliage_index.is_some()).max_by_key(|l| l.cell).expect("fixture: a crown");
    let top = (crown.cell + 1) as f64 * V;
    let mut fauna = Fauna::new(config());
    fauna.set_births_enabled(false);
    let t = fauna.config().skewgaze;
    let gut = fauna.config().founder(SG).gut;
    let b = bird(&mut fauna, &world, (32.5 * V, top + 0.5, 32.5 * V));
    // Land it on the crown with its latch off (a stomach held between the latch's start and the
    // full event, the indep glean test's fixture), by a script at full down-lift.
    let k = gut.capacity(body(&fauna, b).body);
    let held = (gut.full_tolerance - 0.5 * gut.refill_gap) * k;
    assert!(gut.refill_gap > 0.0 && held > gut.s_start(1.0) * k, "fixture: a band where the latch holds");
    {
        let l = fauna.ledger_mut();
        l.introduced_organic_in += held;
        l.introduced_mineral_in += 0.01 * held;
        l.introduced_energy_in += 17.0 * held;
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
    assert_eq!(landed.mobility.perch.map(|p| p.kind), Some(PerchKind::CrownTop), "fixture: on the crown top in {n} ticks");
    assert!(fauna.set_controller(b, Box::new(Scripted::new(vec![Actions::REST]))));
    let feet = (landed.pose.x, landed.pose.y_m, landed.pose.z);
    let at = (feet.0 + 0.5 * t.bill_reach_m, feet.1 - 0.5 * t.glean_depth_m, feet.2);
    let p = pod(&mut fauna, 200, at, PodState::Settled { host: crate::larva::LarvaHost::Stand(stand.id) }, Some(stand.site));
    // Empty its stomach (taken back out of the books) and make it hungry.
    let fruit = std::mem::take(&mut fauna.body_mut(b).stomach.pools[Food::Fruit.index()]);
    {
        let l = fauna.ledger_mut();
        l.introduced_organic_in -= fruit.organic;
        l.introduced_mineral_in -= fruit.mineral;
        l.introduced_energy_in -= fruit.energy;
        let mut a = fauna.body_mut(b);
        a.eating = true;
        a.emergency = false;
        a.nesting.catch_tick = None;
    }
    let h = head(&fauna, p);
    let full = gut.full_tolerance * k;
    let fit0 = ((full - body(&fauna, b).stomach.organic()) / h).floor() as u64;
    assert!(fit0 >= 3, "fixture: room for a few heads ({fit0}) and the pod holds far more (200)");
    let caught = |f: &Fauna| f.view().ledger.rimling.caught;
    let handling = ticks(t.catch_cooldown_s);
    let c0 = caught(&fauna);
    let mut catches: Vec<u64> = Vec::new();
    let mut stopped = None;
    let limit = (fit0 + 4) * handling * 4;
    for _ in 0..limit {
        let before = caught(&fauna);
        fauna.step(&world, &mut flora);
        let a = body(&fauna, b);
        assert!(a.stomach.organic() <= full * (1.0 + 1e-12), "never past the full event: {} > {full}", a.stomach.organic());
        assert_eq!(a.mobility.mode, MobilityMode::Perched, "it sits on its perch");
        if caught(&fauna) > before {
            assert_eq!(caught(&fauna) - before, 1, "one head a tick at most");
            catches.push(fauna.tick());
        }
        if !a.eating {
            stopped = Some((fauna.tick(), a.stomach.organic()));
            break;
        }
    }
    let (stop_tick, s_stop) = stopped.expect("its meal ended within the run");
    let took = caught(&fauna) - c0;
    assert!(took >= fit0, "it took at least the heads that fit its empty stomach: {took} < {fit0}");
    assert!(s_stop + h > full, "it stopped when the next head would not fit: {s_stop} + {h} <= {full}");
    for w in catches.windows(2) {
        assert_eq!(w[1] - w[0], handling, "one head a handling time while it has room: {catches:?}");
    }
    assert_eq!(catches.last(), Some(&stop_tick), "the head that filled it ended the meal");
    // Full, latch off: it takes nothing more while the latch stays off.
    for _ in 0..(4 * handling) {
        fauna.step(&world, &mut flora);
        if body(&fauna, b).eating {
            break;
        }
        assert_eq!(caught(&fauna) - c0, took, "full, it hunts no more for itself");
    }
}

// ------------------------------------------------------------------ decisions

/// A perched bird over a settled pod it gleans (a decision-only scene, no plants: the rule
/// reads the perch's kind), its eating latch on; the bird and the pod.
fn perched_over_pod() -> (World, Flora, Fauna, u64, u64) {
    let world = plain();
    let flora = Flora::new(FloraConfig { groundcover_field: false, ..FloraConfig::default() });
    let mut fauna = Fauna::new(config());
    fauna.set_births_enabled(false);
    let t = fauna.config().skewgaze;
    let feet = (8.0, 6.0, 8.0);
    let b = bird(&mut fauna, &world, feet);
    {
        let mut a = fauna.body_mut(b);
        a.pose = Pose { x: feet.0, y_m: feet.1, z: feet.2, heading_rad: 0.0 };
        a.eating = true;
        a.emergency = false;
        a.mobility.mode = MobilityMode::Perched;
        a.mobility.perch = Some(Perch { kind: PerchKind::CrownTop, anchor: PerchAnchor::Stand { site: Site { x: 32, y: 24, z: 32 }, layer: 0 } });
    }
    let below = (feet.0 + 0.5 * t.bill_reach_m, feet.1 - 0.5 * t.glean_depth_m, feet.2);
    let p = pod(&mut fauna, 10, below, PodState::Settled { host: crate::larva::LarvaHost::Stand(1) }, None);
    (world, flora, fauna, b, p)
}

/// **It hunts again when a head fits**: with its latch on (and, separately, starving with the
/// latch off) a stomach one-tenth of a head short of room takes nothing and does not hunt on
/// (no Search, no ranging); emptied to room for exactly the head plus a tenth, it claims one.
#[test]
fn it_takes_a_head_only_when_the_head_fits_its_stomach() {
    let (world, flora, mut fauna, b, p) = perched_over_pod();
    let gut = fauna.config().founder(SG).gut;
    let k = gut.capacity(body(&fauna, b).body);
    let full = gut.full_tolerance * k;
    let h = head(&fauna, p);
    assert!(full > 2.0 * h, "fixture: a stomach larger than two heads");
    for (what, eating, emergency) in [("eating", true, false), ("starving, latch off", false, true)] {
        {
            let mut a = fauna.body_mut(b);
            a.eating = eating;
            a.emergency = emergency;
            a.nesting.catch_tick = None;
        }
        hold(&mut fauna, b, full - 0.9 * h);
        let (steer, claims) = decide(&mut fauna, &world, &flora, b);
        assert!(claims.is_empty(), "{what}: no room for a head, no claim");
        assert_ne!(steer, Some(crate::Steer::Search), "{what}: full, it does not hunt");
        assert_ne!(steer, Some(crate::Steer::Roam), "{what}: full, it does not range for food");
        hold(&mut fauna, b, full - 1.1 * h);
        let (steer, claims) = decide(&mut fauna, &world, &flora, b);
        assert_eq!(claims, vec![(p, false)], "{what}: room for a head: one claimed for itself");
        assert_eq!(steer, Some(crate::Steer::Search));
    }
}

/// **A parent fills its bill for a hungry chick whatever its stomach holds, at the handling
/// pace**: a founded pair's male, his stomach at the full event and his latch off, his bill
/// empty, a hatched nest with a hungry chick, his mouth at a flying pod inside the ground: he
/// claims one head for the nest; one tick short of the handling time nothing; at it the next.
#[test]
fn a_provisioning_parent_fills_its_bill_at_the_handling_pace_regardless_of_its_stomach() {
    let world = plain();
    let mut flora = Flora::new(FloraConfig { groundcover_field: false, ..FloraConfig::default() });
    let wood = flora.config().species(Plant::Vaulttree).wood_max;
    assert!(flora.apply(&world, FloraCommand::Seed { x: 32, z: 32, species: Plant::Vaulttree, wood }), "fixture: a vaulttree");
    let mut fauna = Fauna::new(config());
    fauna.set_births_enabled(false);
    let [f, m] = crate::skewgaze::found_pair(&mut fauna, &world, &flora, 8.0, 8.0).expect("fixture: a pair at the vaulttree");
    let at = body(&fauna, f).nesting.patch.and_then(|p| p.nest_at).expect("the female holds the ground");
    let t = fauna.config().skewgaze;
    let body_max = fauna.config().founder(SG).core.body_max;
    let egg = t.egg_fraction * body_max;
    let mut cs = [crate::nesting::Chick::default(); crate::nesting::CHICK_SLOTS];
    cs[0] = crate::nesting::Chick { organic: egg, mineral: 0.05 * egg, energy: 18.0 * egg, dose: 0.0, unfed_s: 0.0 };
    fauna.body_mut(f).nesting.nest = Some(crate::nesting::Nest {
        site: at.site,
        count: 1,
        organic: 0.0,
        mineral: 0.0,
        energy: 0.0,
        age_s: t.incubation_s + 0.5 * t.nestling_s,
        hatched: true,
        unfed_s: 0.0,
        owed: 0.0,
        present: false,
        chicks: cs,
        parents: [f, m],
        fledged_any: false,
    });
    // His mouth beside the tree, inside the ground, at a flying pod.
    let patch = body(&fauna, f).nesting.patch.expect("the ground");
    let spot = (patch.x_m + 0.5 * patch.r_m, 3.0, patch.z_m);
    let h = crate::body_of(fauna.config(), &body(&fauna, m)).expect("a body").height_m;
    {
        let mut a = fauna.body_mut(m);
        a.pose = Pose { x: spot.0, y_m: spot.1 - 0.5 * h, z: spot.2, heading_rad: 0.0 };
        a.mobility.perch = None;
        a.eating = false;
        a.emergency = false;
        a.nesting.bill = None;
        a.nesting.catch_tick = None;
    }
    let at_mouth = mouth(&fauna, m);
    let p = pod(&mut fauna, 10, at_mouth, PodState::Flying { goal: None }, None);
    let gut = fauna.config().founder(SG).gut;
    let full = gut.full_tolerance * gut.capacity(body(&fauna, m).body);
    hold(&mut fauna, m, full);
    assert!(!crate::skewgaze::room_for(fauna.config(), &body(&fauna, m), head(&fauna, p)), "fixture: no room for a head");

    let (_, claims) = decide(&mut fauna, &world, &flora, m);
    assert_eq!(claims, vec![(p, true)], "a head claimed for the nest");
    let handling = ticks(t.catch_cooldown_s);
    fauna.tick += handling - 1;
    let (_, claims) = decide(&mut fauna, &world, &flora, m);
    assert!(claims.is_empty(), "nothing inside the handling time");
    fauna.tick += 1;
    let (_, claims) = decide(&mut fauna, &world, &flora, m);
    assert_eq!(claims, vec![(p, true)], "the next head at the handling time");
}
