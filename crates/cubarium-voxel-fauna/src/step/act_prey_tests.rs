//! **ACT-LANE: a hunter's capsule scan is made in the act's parallel pass** ([`super::PreyPlan`]).
//! The plan reads the others as the act began, so the world is not the serial scan's tick for
//! tick; what must hold is that the lane uses a plan only while its body is unchanged and its
//! prey is still there, that hunters and a catching glider still strike, that one prey is
//! killed once whoever struck it, and that the world does not depend on the thread count.

use std::cell::Cell;
use std::sync::atomic::Ordering;

use super::PreyPlan;
use crate::step::predation_fixture::*;
use crate::{Activity, Departure, Fauna, Founder, StartingStores};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Flora, FloraConfig};

thread_local! {
    /// Planned scans the lane used, and those it found stale, on this thread.
    static TURNS: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
}

/// One lane turn with a prey plan: used (`true`) or stale.
pub(super) fn count(used: bool) {
    TURNS.with(|t| {
        let (a, b) = t.get();
        t.set(if used { (a + 1, b) } else { (a, b + 1) });
    });
}

fn turns() -> (u64, u64) {
    TURNS.with(|t| t.replace((0, 0)))
}

/// Two hungry lanternjaws side by side facing +x, one adult shredder (a prey one hit kills)
/// in both their capsules, at noon; their feed held on.
fn two_hunters_one_prey() -> (World, Flora, Fauna, [u64; 2], u64) {
    let world = at_hour(12.0, 3);
    let mut fauna = Fauna::new(hunting_config());
    fauna.set_births_enabled(false);
    let prey = introduce(&mut fauna, &world, Founder::Blind, StartingStores::FULL);
    place(&mut fauna, prey, STRIKER_X + IN_CAPSULE_M, LANE_Z, WEST);
    drive(&mut fauna, prey, 0.0, false);
    let mut hunters = [0; 2];
    for (k, dz) in [(0, -0.05), (1, 0.05)] {
        let lj = introduce(&mut fauna, &world, Founder::Lanternjaw, HUNTING);
        place(&mut fauna, lj, STRIKER_X, LANE_Z + dz, EAST);
        drive(&mut fauna, lj, 0.0, true).store(true, Ordering::Relaxed);
        hunters[k] = lj;
    }
    (world, Flora::new(FloraConfig::default()), fauna, hunters, prey)
}

/// **Both hunters strike the one prey from their planned scans, and it dies once.** The first
/// tick's strikes come from plans the lane used (no lane scan was needed); the prey is killed
/// by one hit and departs once, and the books close.
#[test]
fn two_hunters_strike_one_prey_from_planned_scans_and_it_dies_once() {
    let (world, mut flora, mut fauna, hunters, prey) = two_hunters_one_prey();
    turns();
    let mut struck_at = None;
    for t in 0..40 {
        fauna.step_with(&world, &mut flora, 2);
        let on: Vec<u64> = hunters.iter().filter_map(|&h| fauna.view().animal(h).and_then(|a| a.strike).map(|s| s.prey)).collect();
        if struck_at.is_none() && !on.is_empty() {
            struck_at = Some(t);
            assert!(on.iter().all(|&p| p == prey), "a strike on a body that is not the prey: {on:?}");
        }
        if fauna.view().animal(prey).is_none() {
            break;
        }
    }
    let (used, _) = turns();
    assert!(struck_at.is_some(), "no hunter struck");
    assert!(used >= 1, "the strike did not come from a planned scan");
    assert!(fauna.view().animal(prey).is_none(), "the prey was never killed");
    assert_eq!(fauna.ledger.departed_founder(Founder::Blind, Departure::Killed { by: Founder::Lanternjaw }), 1, "the prey departs once");
    assert_eq!(hits(&fauna), 1, "one hit kills it; a second hunter's lunge finds no body");
    assert_closes(&fauna, "two hunters, one prey");
}

/// **A plan is used only while its body is as planned and its prey is still in the roster.**
/// Its prey killed (gone from the roster) or its body changed since the plan: the lane scans
/// again (`None`). A plan that found nothing stands while its body does.
#[test]
fn a_prey_plan_stands_only_while_its_body_is_unchanged_and_its_prey_is_there() {
    let (_world, _flora, mut fauna, [lj, _], prey) = two_hunters_one_prey();
    fauna.lane(|cx| {
        let i = cx.animals.iter().position(|a| a.id == lj).unwrap();
        let me = cx.animals[i];
        let found = PreyPlan { me, prey: Some(prey) };
        let nothing = PreyPlan { me, prey: None };
        assert_eq!(found.fresh(cx, i), Some(Some(prey)), "unchanged: the planned prey");
        assert_eq!(nothing.fresh(cx, i), Some(None), "unchanged: the planned miss");
        // The body moved since the plan (another body's write, or its own).
        cx.animals[i].pose.x += 0.1;
        assert_eq!(found.fresh(cx, i), None, "a moved body scans again");
        assert_eq!(nothing.fresh(cx, i), None, "a moved body scans again");
        cx.animals[i] = me;
        // The prey left the roster before the hunter's turn (killed earlier in the lane).
        let j = cx.animals.iter().position(|a| a.id == prey).unwrap();
        cx.animals.remove(j);
        let i = cx.animals.iter().position(|a| a.id == lj).unwrap();
        assert_eq!(found.fresh(cx, i), None, "a prey that is gone is never struck from a plan");
        assert_eq!(nothing.fresh(cx, i), Some(None), "a miss does not depend on that prey");
    });
    turns();
}

/// A catching seedporter on its feet with a shredder in its capsule (`sp_shredder_tests`' scene
/// trimmed), two lanternjaws and a grazer between them, and a sleeping grazer out of reach.
fn mixed() -> (World, Flora, Fauna) {
    let world = at_hour(12.0, 861);
    let mut config = hunting_config();
    config.perception.remote_hz = f64::from(crate::TICK_HZ);
    let sp = &mut config.founders[Founder::Seedporter.index()];
    sp.active = Activity::Always;
    sp.catch_bellwings = true;
    sp.catch_gain_min = 0.0;
    sp.catch_ceiling_m = 0.15;
    let h = sp.hunter.as_mut().expect("the seedporter's opportunist table");
    h.strike_reach_length_fraction = 0.8;
    h.jaw_forward_length_fraction = 0.5;
    h.jaw_band_height_fraction = 4.0;
    h.windup_s = 0.1;
    h.lunge_s = 0.15;
    let mut fauna = Fauna::new(config);
    fauna.set_births_enabled(false);
    let s = introduce(&mut fauna, &world, Founder::Seedporter, StartingStores { body: 1.0, reserve: 0.0 });
    place(&mut fauna, s, 3.0, LANE_Z, EAST);
    animal_mut(&mut fauna, s).pose.y_m = SURFACE_M;
    animal_mut(&mut fauna, s).eating = true;
    drive(&mut fauna, s, 0.0, true);
    let phys = fauna.config.founder(Founder::Seedporter);
    let geometry = phys.body_at(animal(&fauna, s).body);
    let h = phys.hunter.unwrap();
    let ahead = (h.jaw_forward_length_fraction + 0.5 * h.strike_reach_length_fraction) * geometry.length_m;
    let share = 0.75 * fauna.config.founder(Founder::Blind).core.body_max.min(h.prey_max_ratio * animal(&fauna, s).body)
        / fauna.config.founder(Founder::Blind).core.body_max;
    let sh = introduce(&mut fauna, &world, Founder::Blind, StartingStores { body: share, reserve: HUNTING.reserve });
    place(&mut fauna, sh, 3.0 + ahead, LANE_Z, EAST);
    animal_mut(&mut fauna, sh).pose.y_m = SURFACE_M;
    drive(&mut fauna, sh, 0.0, false);
    let g = introduce(&mut fauna, &world, Founder::Browser, StartingStores::FULL);
    place(&mut fauna, g, 5.0 + IN_CAPSULE_M, LANE_Z + 1.0, WEST);
    drive(&mut fauna, g, 0.3, false);
    for dz in [0.9, 1.1] {
        let lj = introduce(&mut fauna, &world, Founder::Lanternjaw, HUNTING);
        place(&mut fauna, lj, 5.0, LANE_Z + dz, EAST);
        drive(&mut fauna, lj, 0.2, true);
    }
    (world, Flora::new(FloraConfig::default()), fauna)
}

/// **The world does not depend on the thread count**, with hunters' and a glider's scans
/// planned and used (the stale path is the case above's); and the glider's catch still lands.
#[test]
fn planned_scans_step_to_one_world_at_one_and_four_threads() {
    let run = |threads: usize| {
        let (world, mut flora, mut fauna) = mixed();
        turns();
        let mut saves = Vec::new();
        for _ in 0..50 {
            fauna.step_with(&world, &mut flora, threads);
            saves.push(fauna.save());
        }
        (saves, turns(), fauna.ledger.strikes_by_founder, fauna.ledger.hits_by_founder)
    };
    let (one, (used, stale), strikes, hits) = run(1);
    let (four, turns4, ..) = run(4);
    assert_eq!(one.len(), four.len());
    for (t, (a, b)) in one.iter().zip(&four).enumerate() {
        assert!(a == b, "tick {t}: the world at 4 threads is not the world at 1");
    }
    assert_eq!((used, stale), turns4, "the same plans were used at 1 and 4 threads");
    assert!(used > 0, "no planned scan was used (stale: {stale})");
    assert!(strikes[Founder::Seedporter.index()] > 0, "the glider's catch never struck");
    assert!(strikes[Founder::Lanternjaw.index()] > 0, "no lanternjaw struck");
    assert!(hits[Founder::Seedporter.index()] > 0, "the glider's catch never landed");
}

// ---------------------------------------------------------------------------------------------
// ACT-LANE-TESTS: the independent pass. Expectations from the brief's requirements, not from the
// code's output: a plan of a hunter that changed in any way is refused, the far-body skip never
// changes a scan's answer, and a perched seedporter due to feed still catches from its plan.

use crate::{MobilityMode, Strike, StrikePhase};

/// **A plan is refused once its hunter changed in any way since it was made**: turned in place,
/// hurt, its strike begun or its wanting food dropped, as much as moved; and a planned prey
/// set aside out of the lane (unlisted) is gone. Each change is undone afterwards and the plan
/// stands again, so each refusal is that change's.
#[test]
fn a_prey_plan_is_refused_once_its_hunter_is_turned_hurt_or_set_to_another_course() {
    let (_world, _flora, mut fauna, [lj, _], prey) = two_hunters_one_prey();
    fauna.lane(|cx| {
        let i = cx.animals.iter().position(|a| a.id == lj).unwrap();
        let me = cx.animals[i];
        let plan = PreyPlan { me, prey: Some(prey) };
        assert_eq!(plan.fresh(cx, i), Some(Some(prey)), "fixture: the unchanged plan stands");
        let changes: [(&str, fn(&mut crate::Animal, u64)); 5] = [
            ("turned in place", |a, _| a.pose.heading_rad += 0.05),
            ("hurt", |a, _| a.wound += 0.1),
            ("its strike begun", |a, p| {
                a.strike = Some(Strike { phase: StrikePhase::Windup, ticks_left: 2, prey: p, from_x: a.pose.x, from_z: a.pose.z, lure: false })
            }),
            ("its wanting food turned", |a, _| a.eating = !a.eating),
            ("lifted off its feet", |a, _| a.pose.y_m += 0.25),
        ];
        for (what, change) in changes {
            change(&mut cx.animals[i], prey);
            assert_eq!(plan.fresh(cx, i), None, "a hunter {what} since its plan scans again");
            cx.animals[i] = me;
            assert_eq!(plan.fresh(cx, i), Some(Some(prey)), "{what} undone: the plan stands again");
        }
        // The planned prey set aside out of the lane: gone from the roster, so never struck on
        // the plan's word; back in the lane, the plan stands.
        let aside = cx.animals.set_aside(&|a| a.id == prey);
        assert_eq!(aside.len(), 1, "fixture: the prey is set aside");
        let i = cx.animals.iter().position(|a| a.id == lj).unwrap();
        assert_eq!(plan.fresh(cx, i), None, "a prey set aside is not struck from a plan");
        cx.animals.put_back(aside);
        let i = cx.animals.iter().position(|a| a.id == lj).unwrap();
        assert_eq!(plan.fresh(cx, i), Some(Some(prey)), "the prey back: the plan stands");
    });
    turns();
}

/// SplitMix64: the property case's own seeded draws (no crate RNG, so the cases are fixed).
struct Draw(u64);

impl Draw {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// Uniform in `[lo, hi)`.
    fn in_range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * ((self.next() >> 11) as f64 / (1u64 << 53) as f64)
    }
    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[(self.next() % of.len() as u64) as usize]
    }
}

/// **The far-body skip never changes the capsule scan's answer.** Over seeded scenes (a
/// lanternjaw or a seedporter hunting, one to four bodies of every walking and flying lineage
/// at full or partial size, every one of them its prey), bodies are placed at the edge of the capsule's reach (that body's
/// and the hunter's radii from the jaw's segment: just inside, on, just outside), at the edge
/// of the skip's own bound, and anywhere near; across the ring's seam in half the cases, and
/// perched at different heights where the lineage perches. The unskipped scan is the same
/// scene with an absent lineage's adult width made infinite: the skip's bound is then
/// infinite and no body is passed over. Both must name the same prey (or none).
#[test]
fn the_far_body_skip_never_changes_which_prey_the_scan_names() {
    const CASES: usize = 400;
    let hunters = [Founder::Lanternjaw, Founder::Seedporter];
    let bodies = [Founder::Blind, Founder::Browser, Founder::Lanternjaw, Founder::Capgnawer, Founder::Loftstrider, Founder::Bellwing, Founder::Seedporter];
    let spare = *Founder::ALL.iter().find(|f| !bodies.contains(f)).expect("a lineage the scenes never place");
    // Every placed lineage is either hunter's prey at any size, the widest included: the skip's
    // bound is tight only where the widest body can be named.
    let mut config = hunting_config();
    config.founders[Founder::Seedporter.index()].active = Activity::Always;
    config.founders[Founder::Seedporter.index()].catch_bellwings = true;
    for hf in hunters {
        let h = config.founders[hf.index()].hunter.as_mut().expect("a hunter's table");
        h.prey = [false; Founder::COUNT];
        for f in bodies {
            h.prey[f.index()] = f != hf;
        }
        h.prey_max_ratio = 100.0;
        h.prey_weight = [1.0; Founder::COUNT];
        h.prey_juveniles_only = [false; Founder::COUNT];
        h.prey_ashore_only = [false; Founder::COUNT];
    }
    let widest = bodies.iter().map(|&f| config.founder(f).adult_width_m).fold(0.0, f64::max);
    let world = at_hour(12.0, 29);
    let view = world.view();
    let ring_m = f64::from(view.config.width) * VOXEL_M;
    let depth_m = f64::from(view.config.depth) * VOXEL_M;
    let mut draw = Draw(0xAC7_1A9E);
    let (mut named, mut none, mut seam, mut near_edge) = (0usize, 0usize, 0usize, 0usize);
    for case in 0..CASES {
        let mut fauna = Fauna::new(config.clone());
        fauna.set_births_enabled(false);
        let hf = draw.pick(&hunters);
        let hunter = introduce(&mut fauna, &world, hf, HUNTING);
        let across = case % 2 == 0;
        let heading = draw.pick(&[EAST, WEST]) + draw.in_range(-0.4, 0.4);
        // Across the seam: the hunter within a capsule's length of x = 0, facing over it.
        let hx = if across {
            if heading.sin() > 0.0 { ring_m - draw.in_range(0.05, 1.2) } else { draw.in_range(0.05, 1.2) }
        } else {
            draw.in_range(3.0, 9.0)
        };
        place(&mut fauna, hunter, hx, LANE_Z, heading);
        animal_mut(&mut fauna, hunter).pose.y_m = SURFACE_M;
        let me = animal(&fauna, hunter);
        let phys = *fauna.config.founder(hf);
        let g = phys.body_at(me.body);
        let h = phys.hunter.expect("a hunter's table");
        let (fx, fz) = (heading.sin(), heading.cos());
        let jaw = (hx + h.jaw_forward_length_fraction * g.length_m * fx, LANE_Z + h.jaw_forward_length_fraction * g.length_m * fz);
        let reach = h.strike_reach_length_fraction * g.length_m;
        for _ in 0..1 + draw.next() % 4 {
            let f = draw.pick(&bodies);
            let id = introduce(&mut fauna, &world, f, StartingStores::FULL);
            let pphys = *fauna.config.founder(f);
            let share = if draw.next() % 2 == 0 { 1.0 } else { draw.in_range(0.15, 1.0) };
            let body = share * pphys.core.body_max;
            let pr = pphys.body_at(body).footprint_radius();
            let edge = g.footprint_radius() + pr;
            let bound = g.footprint_radius() + widest / 2.0;
            let off = match draw.next() % 6 {
                0 => edge * (1.0 - 1e-9),
                1 => edge,
                2 => edge * (1.0 + 1e-9),
                3 => bound * (1.0 + draw.in_range(-1e-6, 1e-6)),
                _ => draw.in_range(0.0, 2.5 * bound),
            };
            near_edge += usize::from(off <= bound * (1.0 + 1e-6));
            // A point along the jaw's segment (a little past either end too), then `off` to one
            // side of it.
            let t = draw.in_range(-0.15, 1.15) * reach;
            let side = if draw.next() % 2 == 0 { 1.0 } else { -1.0 };
            let (x, z) = (jaw.0 + t * fx + side * off * fz, jaw.1 + t * fz - side * off * fx);
            let x = x.rem_euclid(ring_m);
            let z = z.clamp(0.05, depth_m - 0.05);
            seam += usize::from(across && (x - hx).abs() > ring_m / 2.0);
            place(&mut fauna, id, x, z, draw.in_range(0.0, std::f64::consts::TAU));
            let mut b = animal_mut(&mut fauna, id);
            b.body = body;
            if matches!(f, Founder::Bellwing | Founder::Seedporter) && draw.next() % 2 == 0 {
                b.mobility.mode = MobilityMode::Perched;
                b.mobility.falling = false;
                b.pose.y_m = SURFACE_M + draw.in_range(0.0, 1.5);
            } else {
                b.pose.y_m = SURFACE_M;
            }
        }
        let i = fauna.animals().iter().position(|a| a.id == hunter).unwrap();
        let skipped = super::prey_in_capsule(&fauna, i, &view, &g, &h);
        fauna.config_mut().founders[spare.index()].adult_width_m = f64::INFINITY;
        assert!(fauna.see().config.founder(spare).adult_width_m.is_infinite(), "fixture: the scan reads the widened table");
        let unskipped = super::prey_in_capsule(&fauna, i, &view, &g, &h);
        assert_eq!(
            skipped, unskipped,
            "case {case}: the skip changed the scan's answer (hunter {} at x {hx:.3} heading {heading:.3}; bodies {:?})",
            hf.name(),
            fauna.animals().iter().map(|a| (a.id, a.founder.map(|f| f.name()), a.pose.x, a.pose.z, a.pose.y_m, a.body)).collect::<Vec<_>>()
        );
        if skipped.is_some() { named += 1 } else { none += 1 }
    }
    // The cases reach both answers, the seam and the edges, or the law was never at stake.
    assert!(named >= CASES / 10 && none >= CASES / 10, "fixture: {named} scans named a prey, {none} none");
    assert!(seam >= CASES / 10, "fixture: only {seam} bodies lay across the seam from their hunter");
    assert!(near_edge >= CASES / 2, "fixture: only {near_edge} bodies at a reach's edge");
}

/// **A perched seedporter due to feed still catches, from its planned scan, and the world is
/// the same at one and three threads.** The seedporter is set perched with a shredder ahead
/// in its capsule and a grazer walking past; it is the only hunter, so the plans the lane used
/// are its own. Its strike starts while it is still perched, on the shredder; the shredder
/// dies once and the books close.
#[test]
fn a_perched_seedporter_due_to_feed_catches_from_its_plan_alike_at_one_and_three_threads() {
    let scene = || {
        let world = at_hour(12.0, 4417);
        let mut config = hunting_config();
        config.perception.remote_hz = f64::from(crate::TICK_HZ);
        let sp = &mut config.founders[Founder::Seedporter.index()];
        sp.active = Activity::Always;
        sp.catch_bellwings = true;
        sp.catch_gain_min = 0.0;
        sp.catch_ceiling_m = 1.0;
        let h = sp.hunter.as_mut().expect("the seedporter's catch table");
        h.prey = [false; Founder::COUNT];
        h.prey[Founder::Blind.index()] = true;
        h.prey_max_ratio = 10.0;
        h.prey_weight = [1.0; Founder::COUNT];
        h.prey_juveniles_only = [false; Founder::COUNT];
        h.prey_ashore_only = [false; Founder::COUNT];
        h.strike_reach_length_fraction = 0.8;
        h.jaw_forward_length_fraction = 0.5;
        h.jaw_band_height_fraction = 4.0;
        h.windup_s = 0.1;
        h.lunge_s = 0.15;
        h.strike_power = 20.0;
        config.founders[Founder::Blind.index()].agility = 0.0;
        config.founders[Founder::Blind.index()].armour = 0.0;
        let mut fauna = Fauna::new(config);
        fauna.set_births_enabled(false);
        let s = introduce(&mut fauna, &world, Founder::Seedporter, StartingStores { body: 1.0, reserve: 0.0 });
        place(&mut fauna, s, 3.0, LANE_Z, EAST);
        {
            let mut a = animal_mut(&mut fauna, s);
            a.pose.y_m = SURFACE_M;
            a.mobility.mode = MobilityMode::Perched;
            // Perched on the ground face it stands on (a perch needs an anchor that holds).
            a.mobility.perch = Some(crate::Perch { kind: crate::PerchKind::Face, anchor: crate::PerchAnchor::Face(a.site) });
            a.mobility.falling = false;
            a.eating = true;
            // Due to feed at its first act (a body's age counts up after the act), holding its feed.
            a.age_ticks = 0;
            a.founder_state.held.feed = 1.0;
        }
        drive(&mut fauna, s, 0.0, true);
        let g = fauna.config.founder(Founder::Seedporter).body_at(animal(&fauna, s).body);
        let h = fauna.config.founder(Founder::Seedporter).hunter.unwrap();
        let ahead = (h.jaw_forward_length_fraction + 0.5 * h.strike_reach_length_fraction) * g.length_m;
        let prey = introduce(&mut fauna, &world, Founder::Blind, StartingStores::FULL);
        place(&mut fauna, prey, 3.0 + ahead, LANE_Z, WEST);
        animal_mut(&mut fauna, prey).pose.y_m = SURFACE_M;
        drive(&mut fauna, prey, 0.0, false);
        let grazer = introduce(&mut fauna, &world, Founder::Browser, StartingStores::FULL);
        place(&mut fauna, grazer, 7.0, LANE_Z + 0.8, WEST);
        drive(&mut fauna, grazer, 0.3, false);
        (world, Flora::new(FloraConfig::default()), fauna, s, prey)
    };
    let run = |threads: usize| {
        let (world, mut flora, mut fauna, s, prey) = scene();
        turns();
        let mut saves = Vec::new();
        let mut perched_strike = None;
        let (mut used, mut stale) = (0, 0);
        for t in 0..60 {
            let before = animal(&fauna, s);
            fauna.step_with(&world, &mut flora, threads);
            saves.push(fauna.save());
            let (u, st) = turns();
            (used, stale) = (used + u, stale + st);
            if let Some(a) = fauna.view().animal(s)
                && before.strike.is_none()
                && let Some(strike) = a.strike
                && perched_strike.is_none()
            {
                perched_strike = Some((t, before.mobility.mode, a.mobility.mode, strike.prey, u));
            }
        }
        assert_closes(&fauna, "the perched catch");
        let killed = fauna.ledger.departed_founder(Founder::Blind, Departure::Killed { by: Founder::Seedporter });
        (saves, (used, stale), perched_strike, killed, fauna.view().animal(prey).is_none(), prey)
    };
    let (one, (used, stale), strike, killed, gone, prey) = run(1);
    let (three, turns3, ..) = run(3);
    let (t, mode_before, mode_at, struck, planned) = strike.expect("the perched seedporter never struck");
    assert_eq!((mode_before, mode_at), (MobilityMode::Perched, MobilityMode::Perched), "tick {t}: its strike began off its perch");
    assert_eq!(struck, prey, "its strike is on the shredder");
    assert!(planned > 0, "tick {t}: the perched strike's tick used no planned scan (all ticks: used {used}, stale {stale})");
    assert!(gone && killed == 1, "the shredder dies once (killed {killed}, gone {gone})");
    assert_eq!(one.len(), three.len());
    for (t, (a, b)) in one.iter().zip(&three).enumerate() {
        assert!(a == b, "tick {t}: the world at 3 threads is not the world at 1");
    }
    assert_eq!((used, stale), turns3, "the same plans were used at 1 and 3 threads");
}
