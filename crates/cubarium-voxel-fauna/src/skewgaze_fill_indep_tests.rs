//! **SKEWGAZE-FILL, independent tests** (Wrysk 2026-12-11: "picking off all the bugs it can ...
//! until its full then leaving"). They sit beside `skewgaze_fill_tests.rs` at its gaps:
//!
//! - the handling gap holds across two pods in reach (no second head inside one handling time
//!   when it switches pods), and each head is booked once with the pods short exactly that;
//! - a meal that starts on the bird's own eating latch ends once (one meal booked) when the next
//!   head would not fit, and the bird hunts again when the latch comes back on;
//! - a starving bird whose eating latch is held off (its stomach above the latch's start) gleans
//!   through whole steps without passing the full event;
//! - with two pods of different head sizes in reach, it never claims a head that does not fit.
//!
//! Expectations come from the requirements: the full event is `full_tolerance · capacity`, read
//! from the config; head sizes are hand-set as shares of the stomach's room, so the number of
//! heads that fit is worked out here, not read from a run. The handling time is an explicit test
//! setting (a whole number of ticks); the rimling's own clocks and the bird's digestion are held
//! still, so a stomach changes only by the heads swallowed and the counts are exact.

use crate::pods::{AgeBin, CAUGHT_HUNTER, PodBins, PodState, RimlingPod, Trip};
use crate::skewgaze::steer_own;
use crate::{Actions, Animal, Command, Fauna, FaunaConfig, Food, Founder, MobilityMode, Perch, PerchAnchor, PerchKind, Pose, Scripted, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, TICK_HZ, Topology, World};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Site, Species as Plant, Taken};

const V: f64 = 0.25;
const SG: Founder = Founder::Skewgaze;
/// The handling time these tests set: 0.5 s, ten ticks at 20 Hz (a whole number of ticks, so
/// the gap between catches is exactly `HANDLING_S · TICK_HZ`).
const HANDLING_S: f64 = 0.5;

// ------------------------------------------------------------------ fixtures

fn plain() -> World {
    let mut w = World::empty(VoxelConfig {
        width: 64,
        height: 64,
        depth: 64,
        voxel_m: V,
        topology: Topology::Torus,
        seed: 47,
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

/// The default config with an explicit handling time, the rimling's clocks held still and the
/// skewgaze's digestion held still (every class's `τ` 1e12 s), so its stomach changes only by
/// what it swallows and the heads that fit are counted exactly.
fn config(handling_s: f64) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.skewgaze.catch_cooldown_s = handling_s;
    c.founders[SG.index()].gut.digestion_s = [1e12; Food::COUNT];
    c.rimling.death_per_s = 0.0;
    c.rimling.lay_every_s = 1e9;
    c.rimling.lift_leaf_s = 0.0;
    c.rimling.hop_s = 1e9;
    c
}

fn handling_ticks() -> u64 {
    (HANDLING_S * f64::from(TICK_HZ)).round() as u64
}

fn body(fauna: &Fauna, id: u64) -> Animal {
    *fauna.animals().iter().find(|a| a.id == id).expect("the body")
}

/// Body `id`'s full event, `full_tolerance · capacity`.
fn full_of(fauna: &Fauna, id: u64) -> f64 {
    let gut = fauna.config().founder(SG).gut;
    gut.full_tolerance * gut.capacity(body(fauna, id).body)
}

/// A pod of `count` heads each holding `head` organic, at `pos`; booked as introduced.
fn pod(fauna: &mut Fauna, count: u32, head: f64, pos: (f64, f64, f64), state: PodState, site: Option<Site>) -> u64 {
    let n = f64::from(count);
    let p = RimlingPod {
        id: 0,
        pos: [pos.0, pos.1, pos.2],
        prev_pos: [pos.0, pos.1, pos.2],
        state,
        count,
        body: n * 0.75 * head,
        reserve: n * 0.25 * head,
        mineral: n * 0.07 * head,
        energy: n * 20.0 * head,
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

/// Body `id`'s stomach set to `organic` as fruit (the larva pool emptied), the change booked as
/// introduced (or taken back out).
fn set_stomach(fauna: &mut Fauna, id: u64, organic: f64) {
    let old = std::mem::take(&mut fauna.body_mut(id).stomach.pools);
    let was: (f64, f64, f64) = old.iter().fold((0.0, 0.0, 0.0), |s, p| (s.0 + p.organic, s.1 + p.mineral, s.2 + p.energy));
    let now = Taken { organic, mineral: 0.01 * organic, energy: 17.0 * organic };
    fauna.body_mut(id).stomach.pools[Food::Fruit.index()] = now;
    let l = fauna.ledger_mut();
    l.introduced_organic_in += now.organic - was.0;
    l.introduced_mineral_in += now.mineral - was.1;
    l.introduced_energy_in += now.energy - was.2;
}

/// A skewgaze landed through whole steps on a real bloomcrown's crown top, its controller a
/// resting script, its latches off (stomach held between the latch's highest start and the full
/// event while it lands). The world, plants, animals, the bird, the stand and its feet.
struct Crown {
    world: World,
    flora: Flora,
    fauna: Fauna,
    b: u64,
    stand: cubarium_voxel_flora::Stand,
    feet: (f64, f64, f64),
}

fn landed_on_crown(cfg: FaunaConfig) -> Crown {
    let world = plain();
    let mut flora = Flora::new(FloraConfig { groundcover_field: false, ..FloraConfig::default() });
    let wood = flora.config().species(Plant::Bloomcrown).wood_max;
    assert!(flora.apply(&world, FloraCommand::Seed { x: 32, z: 32, species: Plant::Bloomcrown, wood }), "fixture: a bloomcrown");
    let stand = *flora.view().stands.iter().find(|s| s.species == Plant::Bloomcrown).expect("the stand");
    let crown = flora.view().layers_at(stand.site).filter(|l| l.foliage_index.is_some()).max_by_key(|l| l.cell).expect("fixture: a crown");
    let top = (crown.cell + 1) as f64 * V;
    let mut fauna = Fauna::new(cfg);
    fauna.set_births_enabled(false);
    let pose = Pose { x: 32.5 * V, y_m: top + 0.5, z: 32.5 * V, heading_rad: 0.0 };
    assert!(fauna.apply(&world, Command::IntroduceAloft { pose, founder: SG, stores: StartingStores::FULL }), "fixture: a skewgaze placed");
    let b = fauna.view().ledger.births - 1;
    let gut = fauna.config().founder(SG).gut;
    let k = gut.capacity(body(&fauna, b).body);
    let held = (gut.full_tolerance - 0.5 * gut.refill_gap) * k;
    assert!(gut.refill_gap > 0.0 && held > gut.s_start(1.0) * k, "fixture: a band where the eating latch holds off");
    set_stomach(&mut fauna, b, held);
    {
        let mut a = fauna.body_mut(b);
        a.eating = false;
        a.emergency = false;
        a.bout = None;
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
    Crown { world, flora, fauna, b, stand, feet }
}

impl Crown {
    /// A settled pod on the stand at `(plane, depth)` shares of bill reach (along x from the
    /// feet) and glean depth (below the feet): inside the glean rule for shares in (0, 1).
    fn glean_pod(&mut self, count: u32, head: f64, plane: f64, depth: f64) -> u64 {
        let t = self.fauna.config().skewgaze;
        let at = (self.feet.0 + plane * t.bill_reach_m, self.feet.1 - depth * t.glean_depth_m, self.feet.2);
        let state = PodState::Settled { host: crate::larva::LarvaHost::Stand(self.stand.id) };
        pod(&mut self.fauna, count, head, at, state, Some(self.stand.site))
    }

    fn step(&mut self) {
        self.fauna.step(&self.world, &mut self.flora);
    }
}

fn caught(f: &Fauna) -> u64 {
    f.view().ledger.rimling.caught
}

fn meals(f: &Fauna) -> u64 {
    f.view().ledger.meals_by_founder_kind[SG.index()].iter().sum()
}

fn heads_of(f: &Fauna, p: u64) -> u32 {
    f.pods().get(p).map_or(0, |q| q.count)
}

fn organic_of(f: &Fauna, p: u64) -> f64 {
    f.pods().get(p).map_or(0.0, RimlingPod::organic)
}

// ------------------------------------------------------------------ through the fauna's step

/// **One head per handling time across two pods, each booked once** (requirements 1 and 5): a
/// hungry bird on a crown with two settled pods in glean reach, heads a thousandth of its stomach
/// (its gut never the limit here): the nearer pod holds two heads, the other many. Four catches
/// come exactly one handling time apart, also across the switch from the emptied pod to the
/// other; at most one head a tick; the nearer pod is gone and the other short by two; the rimling
/// books count four heads, once, and the organic they book is what the pods lost.
#[test]
fn the_handling_gap_holds_when_it_switches_pods_and_each_head_is_booked_once() {
    let mut s = landed_on_crown(config(HANDLING_S));
    let full = full_of(&s.fauna, s.b);
    let h = full / 1000.0;
    let near = s.glean_pod(2, h, 0.25, 0.25);
    let far = s.glean_pod(40, h, -0.5, 0.5);
    set_stomach(&mut s.fauna, s.b, 0.0);
    {
        let mut a = s.fauna.body_mut(s.b);
        a.eating = true;
        a.emergency = false;
        a.nesting.catch_tick = None;
    }
    let (o0, c0) = (organic_of(&s.fauna, near) + organic_of(&s.fauna, far), caught(&s.fauna));
    let booked0 = s.fauna.view().ledger.rimling.adults_caught[CAUGHT_HUNTER];
    let gap = handling_ticks();
    let mut catches = Vec::new();
    for _ in 0..(6 * gap) {
        let before = caught(&s.fauna);
        s.step();
        let now = caught(&s.fauna);
        assert!(now - before <= 1, "one head a tick at most (tick {})", s.fauna.tick());
        if now > before {
            catches.push(s.fauna.tick());
        }
        if catches.len() == 4 {
            break;
        }
    }
    assert_eq!(catches.len(), 4, "four catches within six handling times: {catches:?}");
    for w in catches.windows(2) {
        assert_eq!(w[1] - w[0], gap, "exactly one handling time ({gap} ticks) between catches, across pods: {catches:?}");
    }
    assert_eq!(heads_of(&s.fauna, near), 0, "fixture: the nearer pod taken first, and emptied");
    assert!(s.fauna.pods().get(near).is_none(), "an emptied pod is removed");
    assert_eq!(heads_of(&s.fauna, far), 38, "the other pod short exactly the two heads taken from it");
    assert_eq!(caught(&s.fauna) - c0, 4, "four heads booked caught");
    let booked = s.fauna.view().ledger.rimling.adults_caught[CAUGHT_HUNTER];
    assert_eq!(booked.heads - booked0.heads, 4.0, "four hunter heads booked, once each");
    let lost = o0 - organic_of(&s.fauna, far);
    assert!((lost - 4.0 * h).abs() <= 1e-9 * h, "the pods lost four heads' organic: {lost} vs {}", 4.0 * h);
    assert!(
        (booked.organic - booked0.organic - lost).abs() <= 1e-9 * h,
        "the organic booked caught is what the pods lost: {} vs {lost}",
        booked.organic - booked0.organic
    );
}

/// **A meal on its own latch ends once when the next head would not fit, and it hunts again when
/// the latch comes back** (requirements 1-3): a fed bird on a crown over a pod of heads each
/// `full / 5.5` (five fit an empty stomach, a sixth does not). Its stomach emptied, its own
/// eating latch comes on (a bout begins); it takes exactly five heads, never passes the full
/// event, and the head after which the next would not fit ends the meal: the latch off and one
/// meal booked. Full, for two handling times it takes nothing and no second meal is booked.
/// Its stomach emptied again (standing in for digestion), its latch comes back on and it takes a
/// head within one handling time.
#[test]
fn a_meal_on_its_own_latch_ends_once_when_full_and_it_hunts_again_when_the_latch_returns() {
    let mut s = landed_on_crown(config(HANDLING_S));
    let full = full_of(&s.fauna, s.b);
    let h = full / 5.5;
    let p = s.glean_pod(30, h, 0.5, 0.5);
    let gap = handling_ticks();
    // Its stomach emptied: its own latch must come on.
    set_stomach(&mut s.fauna, s.b, 0.0);
    let (m0, c0) = (meals(&s.fauna), caught(&s.fauna));
    let mut on = None;
    let mut stopped = None;
    for _ in 0..(12 * gap) {
        let before = caught(&s.fauna);
        s.step();
        let a = body(&s.fauna, s.b);
        assert!(a.stomach.organic() <= full * (1.0 + 1e-12), "never past the full event: {} > {full}", a.stomach.organic());
        if on.is_none() && a.eating {
            assert!(a.bout.is_some(), "its latch came on with a bout");
            on = Some(s.fauna.tick());
        }
        if on.is_some() && !a.eating {
            assert!(caught(&s.fauna) > before, "the meal ends on a catch");
            stopped = Some(a.stomach.organic());
            break;
        }
    }
    assert!(on.is_some(), "its own eating latch came on with its stomach empty");
    let s_stop = stopped.expect("its meal ended within twelve handling times");
    let took = caught(&s.fauna) - c0;
    assert_eq!(took, 5, "it took the five heads that fit an empty stomach, and no sixth");
    assert!(s_stop + h > full, "the meal ended only once the next head would not fit: {s_stop} + {h} <= {full}");
    assert_eq!(meals(&s.fauna) - m0, 1, "one meal booked");
    for _ in 0..(2 * gap) {
        s.step();
        let a = body(&s.fauna, s.b);
        if a.eating {
            break;
        }
        assert_eq!(caught(&s.fauna) - c0, took, "full and its latch off, it takes nothing");
    }
    assert!(!body(&s.fauna, s.b).eating, "full, its latch stays off");
    assert_eq!(meals(&s.fauna) - m0, 1, "the full event booked once, not again while it sits full");
    assert!(heads_of(&s.fauna, p) > 0, "fixture: the pod still holds heads");
    // Digested (emptied by hand): its latch comes back on and it takes a head within a handling
    // time of that.
    set_stomach(&mut s.fauna, s.b, 0.0);
    let back = caught(&s.fauna);
    let mut on_again = None;
    for _ in 0..(4 * gap) {
        s.step();
        if on_again.is_none() && body(&s.fauna, s.b).eating {
            on_again = Some(s.fauna.tick());
        }
        if caught(&s.fauna) > back {
            break;
        }
    }
    let t_on = on_again.expect("its eating latch came back on");
    assert!(caught(&s.fauna) > back, "it hunts again once its latch is back on");
    assert!(s.fauna.tick() - t_on <= gap, "a head within one handling time of the latch returning");
}

/// **A starving bird with its eating latch held off fills to the last head that fits, never
/// past** (requirements 2 and 3): a bird on a crown, its reserve starving (hunger midway between
/// `wake_hunger` and empty, its emergency latch on), its stomach held above the highest the
/// eating latch starts at, so only the emergency path hunts. Heads are two-fifths of its room:
/// two fit, a third would pass the full event (a stomach still under the full event, as a
/// stomach-only test would read it). Through whole steps it takes exactly the two, its latch
/// stays off and its emergency on, and its stomach never passes the full event.
#[test]
fn a_starving_bird_on_the_emergency_path_never_takes_a_head_past_the_full_event() {
    let mut s = landed_on_crown(config(HANDLING_S));
    let phys = *s.fauna.config().founder(SG);
    let full = full_of(&s.fauna, s.b);
    let k = phys.gut.capacity(body(&s.fauna, s.b).body);
    let held = (phys.gut.full_tolerance - 0.5 * phys.gut.refill_gap) * k;
    assert!(held > phys.gut.s_start(1.0) * k, "fixture: above the eating latch's highest start");
    let room = full - held;
    let h = room / 2.5;
    assert!(held + 2.0 * h < full && held + 3.0 * h > full, "fixture: two heads fit, a third does not");
    let p = s.glean_pod(30, h, 0.5, 0.5);
    set_stomach(&mut s.fauna, s.b, held);
    let cap = phys.core.reserve_of(body(&s.fauna, s.b).body);
    let hunger = 0.5 * (phys.wake_hunger + 1.0);
    {
        let was = body(&s.fauna, s.b).reserve;
        let mut a = s.fauna.body_mut(s.b);
        a.reserve = (1.0 - hunger) * cap;
        a.eating = false;
        a.emergency = true;
        a.bout = None;
        a.nesting.catch_tick = None;
        let now = a.reserve;
        drop(a);
        s.fauna.ledger_mut().introduced_organic_in += now - was;
    }
    let c0 = caught(&s.fauna);
    for _ in 0..(6 * handling_ticks()) {
        s.step();
        let a = body(&s.fauna, s.b);
        assert!(a.emergency, "fixture: its emergency latch stays on");
        assert!(!a.eating, "fixture: its eating latch stays off (only the starving path hunts)");
        assert!(a.stomach.organic() <= full * (1.0 + 1e-12), "never past the full event: {} > {full}", a.stomach.organic());
    }
    let took = caught(&s.fauna) - c0;
    assert_eq!(took, 2, "starving, it took the two heads that fit and not the third");
    assert_eq!(heads_of(&s.fauna, p), 30 - took as u32, "the pod short exactly the heads taken");
}

// ------------------------------------------------------------------ decisions

/// Body `id`'s claims `(pod, for_nest)` on a freshly frozen view (cleared after).
fn claims(fauna: &mut Fauna, world: &World, flora: &Flora, id: u64) -> Vec<(u64, bool)> {
    let view = world.view();
    let bins = PodBins::build(fauna.pods(), view.config.wrap_m(), 2.0, fauna.tick());
    fauna.core_mut().pod_bins = bins;
    let cfg = fauna.config().clone();
    let tick = fauna.tick();
    let maps = crate::nesting::claim_maps(&view, &cfg, fauna.animals().iter(), tick);
    fauna.core_mut().claims = maps;
    let fv = flora.view();
    crate::own::Own::run_id(fauna, id, |o| steer_own(o, &view, &fv, 1.0)).expect("the body decides");
    let out = fauna.core().pod_catches.iter().map(|c| (c.pod, c.for_nest)).collect();
    fauna.core_mut().pod_catches.clear();
    out
}

/// **Each pod's own head decides whether it fits** (requirement 2): a bird perched on leaves
/// (a decision-only scene) with two settled pods in glean reach, the nearer of heads twice its
/// room, the farther of heads a fifth of it. It never claims the nearer pod's head; with the
/// latch on, and starving with the latch off, whatever it claims is the farther pod's, for
/// itself. Emptied so both fit, it claims the nearer (the glean rule's order, unchanged).
#[test]
fn it_never_claims_a_head_that_does_not_fit_when_another_pod_has_smaller_heads() {
    let world = plain();
    let flora = Flora::new(FloraConfig { groundcover_field: false, ..FloraConfig::default() });
    let mut fauna = Fauna::new(config(HANDLING_S));
    fauna.set_births_enabled(false);
    let t = fauna.config().skewgaze;
    let feet = (8.0, 6.0, 8.0);
    let pose = Pose { x: feet.0, y_m: feet.1, z: feet.2, heading_rad: 0.0 };
    assert!(fauna.apply(&world, Command::IntroduceAloft { pose, founder: SG, stores: StartingStores::FULL }), "fixture: a skewgaze placed");
    let b = fauna.view().ledger.births - 1;
    {
        let mut a = fauna.body_mut(b);
        a.pose = pose;
        a.mobility.mode = MobilityMode::Perched;
        a.mobility.perch = Some(Perch { kind: PerchKind::CrownTop, anchor: PerchAnchor::Stand { site: Site { x: 32, y: 24, z: 32 }, layer: 0 } });
    }
    let full = full_of(&fauna, b);
    let room = 0.1 * full;
    let settled = PodState::Settled { host: crate::larva::LarvaHost::Stand(1) };
    let big = pod(&mut fauna, 10, 2.0 * room, (feet.0 + 0.2 * t.bill_reach_m, feet.1 - 0.2 * t.glean_depth_m, feet.2), settled, None);
    let small = pod(&mut fauna, 10, 0.2 * room, (feet.0 - 0.6 * t.bill_reach_m, feet.1 - 0.6 * t.glean_depth_m, feet.2), settled, None);
    for (what, eating, emergency) in [("eating", true, false), ("starving, latch off", false, true)] {
        set_stomach(&mut fauna, b, full - room);
        {
            let mut a = fauna.body_mut(b);
            a.eating = eating;
            a.emergency = emergency;
            a.nesting.catch_tick = None;
            a.nesting.glean = None;
        }
        let got = claims(&mut fauna, &world, &flora, b);
        assert!(!got.iter().any(|c| c.0 == big), "{what}: the nearer pod's head (twice its room) is not claimed: {got:?}");
        assert!(got.iter().all(|&c| c == (small, false)), "{what}: anything claimed is a small head, for itself: {got:?}");
    }
    set_stomach(&mut fauna, b, 0.0);
    {
        let mut a = fauna.body_mut(b);
        a.eating = true;
        a.emergency = false;
        a.nesting.catch_tick = None;
        a.nesting.glean = None;
    }
    assert_eq!(claims(&mut fauna, &world, &flora, b), vec![(big, false)], "fixture: with room for both, the nearer pod in reach");
}
