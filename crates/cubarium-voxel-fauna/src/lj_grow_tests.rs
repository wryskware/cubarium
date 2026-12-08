//! **ECO-LJ-GROW** (2026-12-02): a lanternjaw young shed by its host must be able to reach
//! breeding size inside its life (`runs/eco-lj-hunter-2026-12-01/prediction-grow.md`). Choice C
//! made a hatchling poor at finding and digesting carrion, both rising to the adult's only at
//! breeding size; a fresh pair of worlds then matured no young at all. The first instar now ends
//! at [`FaunaConfig::hatchling_ramp_end_fraction`] of `body_max` (the shedding size by default).
//!
//! These cases hold the mechanism on the sim's own stages (digestion, upkeep, growth):
//! - the juvenile factor starts at the hatch fraction, rises linearly to 1 at the knob's
//!   size (never past breeding size), never falls, and touches nothing else;
//! - a fed young at several sizes gains structure at what the hand budget says:
//!   `b (y k throughput f(b) / tau - upkeep) / (1 + floor reserve_cap)`;
//! - a shed young fed for part of every world day reaches breeding size inside the shortest
//!   life a newborn can draw, and clearly sooner than under the ramp to breeding size (C's
//!   shape);
//! - a save written before the knob existed loads with its default (saves are by field name).
//!
//! **The pace.** As in `lj_young_tests`, the long cases run the lanternjaw's metabolism [`PACE`]
//! times faster, every rate alike (upkeep, digestion, growth ceiling, and the world day and
//! lifespan they are measured against), so every ratio is the shipped rule's on a shorter clock.

use super::maintenance;
use super::predation_fixture::{animal, clock_off, introduce};
use crate::{DT, Fauna, FaunaConfig, Food, Founder, StartingStores};
use cubarium_voxel_flora::Taken;

const LJ: Founder = Founder::Lanternjaw;
const PACE: f64 = 200.0;

/// The juvenile factor the requirement states, written independently of the sim's code:
/// `at_hatch` at `body_min`, linear to 1 at `end_fraction · body_max` (capped at breeding
/// size), 1 from there on.
fn expected_factor(c: &FaunaConfig, at_hatch: f64, end_fraction: f64, body: f64) -> f64 {
    let sc = &c.founder(LJ).core;
    let end = (end_fraction * sc.body_max).min(sc.birth_body);
    if end <= sc.body_min || body >= end {
        1.0
    } else {
        at_hatch + (1.0 - at_hatch) * ((body - sc.body_min) / (end - sc.body_min)).max(0.0)
    }
}

/// Hand-built sizes, so no shipped body is read: hatch 0.1, breeding 0.7, full grown 2.0.
fn sized() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let core = &mut c.founders[LJ.index()].core;
    core.body_min = 0.1;
    core.birth_body = 0.7;
    core.body_max = 2.0;
    c.hatchling_carrion_throughput_fraction = 0.25;
    c
}

#[test]
fn the_first_instar_ends_where_the_knob_says_and_never_past_breeding_size() {
    let mut c = sized();
    let carrion = |c: &FaunaConfig, body: f64| c.digestion_food_factor(LJ, body, Food::Carrion);
    // End at 0.1 of 2.0 = 0.2: halfway (0.15) is halfway between 0.25 and 1.
    c.hatchling_ramp_end_fraction = 0.1;
    for (body, want) in [(0.1, 0.25), (0.15, 0.625), (0.2, 1.0), (0.45, 1.0), (0.7, 1.0), (2.0, 1.0)] {
        let got = carrion(&c, body);
        assert!((got - want).abs() < 1e-12, "end 0.2, body {body}: {got} against {want}");
    }
    // A knob past breeding size is breeding size: C's ramp, halfway at 0.4.
    for end in [0.35, 0.6, 1.0] {
        c.hatchling_ramp_end_fraction = end;
        assert!((carrion(&c, 0.4) - 0.625).abs() < 1e-12, "end {end} clamps to breeding size");
        assert_eq!(carrion(&c, 0.7), 1.0);
    }
    // A ramp ending at or under hatch size is no ramp.
    for end in [0.0, 0.03, 0.05] {
        c.hatchling_ramp_end_fraction = end;
        assert_eq!(carrion(&c, 0.1), 1.0, "end {end}");
    }
    // Other foods and other lineages never see it.
    c.hatchling_ramp_end_fraction = 0.1;
    assert_eq!(c.digestion_food_factor(LJ, 0.1, Food::Litter), 1.0);
    assert_eq!(c.digestion_food_factor(Founder::Seedporter, 0.1, Food::Carrion), 1.0);
}

#[test]
fn the_ramp_never_falls_and_stays_between_the_hatch_fraction_and_one() {
    let mut c = sized();
    for at_hatch in [0.0, 0.25, 0.9] {
        c.hatchling_carrion_throughput_fraction = at_hatch;
        for end in [0.0, 0.05, 0.09, 0.2, 0.35, 1.0] {
            c.hatchling_ramp_end_fraction = end;
            let mut last = 0.0f64;
            for i in 0..=400 {
                let body = 0.1 + 1.9 * f64::from(i) / 400.0;
                let got = c.digestion_food_factor(LJ, body, Food::Carrion);
                assert!(got >= last - 1e-15, "hatch {at_hatch}, end {end}: falls at {body}");
                assert!((at_hatch - 1e-15..=1.0).contains(&got), "hatch {at_hatch}, end {end}, body {body}: {got}");
                assert!((got - expected_factor(&c, at_hatch, end, body)).abs() < 1e-12, "hatch {at_hatch}, end {end}, body {body}");
                last = got;
            }
        }
    }
}

/// The shipped lanternjaw on a [`PACE`]d clock.
fn paced(end_fraction: f64) -> FaunaConfig {
    paced_by(end_fraction, PACE)
}

/// The shipped lanternjaw with every rate `pace` times faster.
fn paced_by(end_fraction: f64, pace: f64) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.hatchling_ramp_end_fraction = end_fraction;
    c.life.ecological_day_s /= pace;
    let p = &mut c.founders[LJ.index()];
    p.core.maintenance_per_s *= pace;
    p.core.growth_max_per_s *= pace;
    p.core.lifespan_median_s /= pace;
    p.motor_respiration_per_s *= pace;
    p.gut.bite_per_body_s *= pace;
    for t in p.gut.digestion_s.iter_mut() {
        *t /= pace;
    }
    c
}

/// One lanternjaw at `body` (a fraction of `body_max`) with its reserve on the young's growth
/// floor, awake, its stomach empty.
fn young(c: FaunaConfig, body_fraction: f64) -> (Fauna, u64) {
    let world = clock_off(1202);
    let mut f = Fauna::new(c.clone());
    let floor = c.founder(LJ).core.growth_reserve_floor;
    let id = introduce(&mut f, &world, LJ, StartingStores { body: body_fraction, reserve: floor });
    (f, id)
}

/// Fill the carrion pool to the stomach's capacity with fully N-funded meat.
fn fill(f: &mut Fauna, id: u64) {
    let k = f.config().founder(LJ).gut.capacity(animal(f, id).body);
    let mut a = f.body_mut(id);
    a.stomach.pools[Food::Carrion.index()] = Taken { organic: k, mineral: 0.125 * k, energy: 2.0 * k };
}

/// One tick of the stages that move a young's stores: upkeep, digestion, growth (the sim's order).
fn tick(f: &mut Fauna) {
    f.in_stage(|c, b| maintenance::maintenance(c, b, 1));
    f.in_stage(|c, b| maintenance::digest(c, b, 1));
    f.in_stage(|c, b| {
        maintenance::grow(c, b, 1);
    });
}

#[test]
fn a_fed_young_grows_at_the_hand_budget_at_every_size() {
    // A tenth of [`PACE`]: on the 12-minute day the shipped young's carrion turnover is about
    // ten times the old 2-hour day's, and at the full pace a tick digests ~5 % of the stomach,
    // a step coarse enough to move the result by more than the tolerance.
    let mut c = paced_by(FaunaConfig::default().hatchling_ramp_end_fraction, PACE / 10.0);
    // A growth ceiling far above any income, so growth takes all but a sliver over the floor:
    // at the shipped ceiling the reserve rides ~1 % of its cap above the floor, a margin that
    // rises with income and would hide ~2 % of a window's growth inside the steep ramp. On
    // main's numbers x50 still left about 0.3 % of it in (income ~0.117/s of body in the ramp
    // against a x50 ceiling of ~0.28 kg/s at the full pace), so the ceiling is raised 500-fold.
    c.founders[LJ.index()].core.growth_max_per_s *= 500.0;
    let ph = *c.founder(LJ);
    let sc = ph.core;
    let end = c.hatchling_ramp_end_fraction;
    let h = c.hatchling_carrion_throughput_fraction;
    let meat = Food::Carrion;
    // Inside the first instar, at its end, and two sizes on the way to breeding size (each
    // window ends short of it: past it the floor goes and the brood takes its share).
    let mid = 0.5 * (sc.body_min + end * sc.body_max);
    for body in [mid, end * sc.body_max * 1.001, 0.5 * (end * sc.body_max + sc.birth_body), 0.8 * sc.birth_body] {
        let (mut f, id) = young(c.clone(), body / sc.body_max);
        // Warm up: the reserve settles just above the floor at the rate growth needs.
        for _ in 0..20 {
            fill(&mut f, id);
            tick(&mut f);
        }
        let (b0, n) = (animal(&f, id).body, 40);
        for _ in 0..n {
            fill(&mut f, id);
            tick(&mut f);
        }
        let b1 = animal(&f, id).body;
        assert!(b1 < sc.birth_body, "the window stays under breeding size");
        let b = 0.5 * (b0 + b1);
        let tau = ph.gut.digestion_s[meat.index()] / (ph.gut.throughput_factor(b, sc.body_max) * expected_factor(&c, h, end, b));
        let income = ph.yield_for(meat) * ph.gut.stomach_k / tau;
        let want = b * (income - sc.maintenance_per_s) / (1.0 + sc.growth_reserve_floor * sc.reserve_cap) * f64::from(n) * DT;
        let got = b1 - b0;
        // 0.5 %: the growth step's margin over the floor (above) and evaluating the rate at the
        // window's mean body, both well under it.
        assert!((got / want - 1.0).abs() < 0.005, "body {body:.4}: grew {got:.3e} against the budget's {want:.3e}");
    }
}

/// Ticks for a young shed at `parasite_detach_body_fraction` to reach breeding size when its
/// stomach is kept full for `fed` of every world day and nothing is put in it for the rest
/// (it digests what it holds). `None` past `limit` ticks.
fn ticks_to_breed(c: FaunaConfig, fed: f64, limit: u64) -> Option<u64> {
    let (mut f, id) = young(c.clone(), c.parasite_detach_body_fraction);
    let sc = c.founder(LJ).core;
    let day = (c.life.ecological_day_s / DT).round() as u64;
    for t in 0..limit {
        if ((t % day) as f64) < fed * day as f64 {
            fill(&mut f, id);
        }
        tick(&mut f);
        if animal(&f, id).body >= sc.birth_body {
            return Some(t + 1);
        }
    }
    None
}

#[test]
fn a_shed_young_fed_part_of_each_day_breeds_inside_the_shortest_life() {
    // Fed 35 % of every day (the stomach then digests what it holds): inside the free young's
    // measured share of the gut's ceiling, 0.33-0.42 of C's reduced one and 0.5-0.7 of the full
    // one (prediction-grow.md). Hand budget on the 12-minute day (shed at 0.09 of body_max,
    // breeding at 0.35, carrion tau 313 s at full size, stomach_k 0.15, yield 0.75): about 10
    // world days from shedding with the ramp ending at the shedding size, about 17 under C's
    // ramp, against the shortest life's 40 (half the 80-day median). With the stomach full all
    // day the growth ceiling binds over most of the way and the gap narrows to about 5.4 days
    // against 6.8 (x1.26), so the margin below asks for less than that.
    let fed = 0.35;
    let shipped = paced(FaunaConfig::default().hatchling_ramp_end_fraction);
    // The shortest life a newborn draws: it must still have time to lay after this.
    let life = shipped.life.lifespan_draw_min * shipped.founder(LJ).core.lifespan_median_s;
    let limit = (life / DT) as u64;
    let now = ticks_to_breed(shipped, fed, 4 * limit).expect("a fed shed young matures");
    assert!(now < limit, "matured in {now} ticks; the shortest life is {limit}");
    // C's ramp to breeding size, same feeding: every size it passes through feeds it no better,
    // and the reduced share at shedding (0.37 of the adult's) costs it well over a tenth more.
    let c_ramp = ticks_to_breed(paced(1.0), fed, 4 * limit);
    assert!(c_ramp.is_none_or(|t| t as f64 > 1.15 * now as f64), "C's ramp matured in {c_ramp:?} ticks against {now}");
}

/// An old save, written before `hatchling_ramp_end_fraction` existed, loads with its default:
/// the config is saved by field name, a key the save lacks takes the default, and the schema
/// does not move.
#[test]
fn a_save_without_the_ramp_end_loads_the_default() {
    use ciborium::Value;
    use cubarium_voxel::statecodec;
    let mut c = FaunaConfig::default();
    let default_end = c.hatchling_ramp_end_fraction;
    c.hatchling_ramp_end_fraction = 0.5;
    let world = clock_off(1207);
    let mut f = Fauna::new(c.clone());
    introduce(&mut f, &world, LJ, crate::StartingStores::FULL);
    // A save that carries the key keeps its value.
    let kept = Fauna::load(&f.save()).unwrap();
    assert_eq!(kept.config().hatchling_ramp_end_fraction, 0.5);
    // The same save with the key removed, as an older writer left it.
    let mut env: Value = statecodec::decode(&f.save()).unwrap();
    let blob = &mut env.as_map_mut().unwrap().iter_mut().find(|(k, _)| k.as_text() == Some("config")).unwrap().1;
    let mut doc: Value = ciborium::from_reader(blob.as_bytes().unwrap().as_slice()).unwrap();
    let map = doc.as_map_mut().unwrap();
    let len = map.len();
    map.retain(|(k, _)| k.as_text() != Some("hatchling_ramp_end_fraction"));
    assert_eq!(map.len(), len - 1, "fixture: the save carried the key");
    let mut bytes = vec![];
    ciborium::into_writer(&doc, &mut bytes).unwrap();
    *blob = Value::Bytes(bytes);
    let back = Fauna::load(&statecodec::encode(&env)).unwrap();
    assert_eq!(back.config().hatchling_ramp_end_fraction, default_end);
    let mut want = c;
    want.hatchling_ramp_end_fraction = default_end;
    assert_eq!(back.config(), &want, "nothing else moves");
}
