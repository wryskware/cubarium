//! **Animal lifespan** (`design/handoffs/voxel-lifespan-defence-2026-09-25.md`, A): a body
//! past its own drawn lifespan departs as [`Departure::Aged`] and leaves carrion like any
//! other death. Short test lifespans; every test under 200 ticks; no pinned hashes.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_fauna::{
    Command, Departure, Fauna, FaunaConfig, Founder, LifeConfig, Reproduction, StartingStores,
    draw_lifespan_ticks,
};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site};

fn plain(width: u32, top: u32) -> World {
    let mut w = World::empty(VoxelConfig {
        width,
        height: 10,
        depth: 1,
        voxel_m: 1.0,
        seed: 5,
        ..VoxelConfig::default()
    });
    for x in 0..width as i64 {
        for y in 1..=top {
            w.apply(WorldCommand::SetMaterial {
                x,
                y,
                z: 0,
                material: Material::Soil,
            });
        }
    }
    w
}

/// Every body kind's median lifespan set to `median_s`.
fn short_lived(median_s: f64) -> FaunaConfig {
    let mut c = FaunaConfig::placeholder();
    c.frondgrazer.lifespan_median_s = median_s;
    for f in Founder::ALL {
        c.founders[f.index()].core.lifespan_median_s = median_s;
    }
    c
}

fn founder(fauna: &mut Fauna, world: &World, x: i64, f: Founder) -> u64 {
    let id = fauna.view().ledger.births;
    assert!(fauna.apply(
        world,
        Command::IntroduceFounder {
            x,
            z: 0,
            founder: f,
            stores: StartingStores::FULL,
            heading_rad: 0.0,
        }
    ));
    id
}

fn residuals(fauna: &Fauna, flora: &Flora) {
    let v = fauna.view();
    let fv = flora.view();
    for (got, what) in [
        (v.organic() - v.ledger.expected_organic(), "fauna organic"),
        (v.mineral() - v.ledger.expected_mineral(), "fauna mineral"),
        (v.energy() - v.ledger.expected_energy(), "fauna energy"),
        (fv.organic() - fv.ledger.expected_organic(), "flora organic"),
        (fv.mineral() - fv.ledger.expected_mineral(), "flora mineral"),
        (fv.energy() - fv.ledger.expected_energy(), "flora energy"),
    ] {
        assert!(got.abs() <= 1e-9, "{what} residual {got:e}");
    }
}

/// A body past its lifespan departs as `Aged`, leaves its whole body as carrion, and both
/// ledgers close.
#[test]
fn a_body_past_its_lifespan_departs_aged_and_leaves_carrion() {
    let world = plain(6, 2);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(short_lived(4.0));
    let id = founder(&mut fauna, &world, 2, Founder::Browser);
    let a = *fauna.view().animal(id).expect("placed");
    assert!(a.lifespan_ticks > 0, "a lifespan was drawn");
    let organic = a.organic();
    let mut ticks = 0;
    while !fauna.view().animals.is_empty() && ticks < 200 {
        fauna.step(&world, &mut flora);
        ticks += 1;
    }
    let l = fauna.view().ledger;
    assert!(fauna.view().animals.is_empty(), "gone within 200 ticks");
    assert_eq!(l.departed(Departure::Aged), 1);
    assert_eq!(l.departed_founder(Founder::Browser, Departure::Aged), 1);
    assert_eq!(
        l.departed(Departure::Starved) + l.departed(Departure::Drowned),
        0
    );
    assert_eq!(l.deaths, 1);
    assert_eq!(l.deaths_accounted(), 1, "aged is a death cause");
    // REMAINS: the body stays a body, a remains record holding it.
    let left: f64 = fauna.view().remains.iter().map(|r| r.held.organic).sum();
    assert_eq!(fauna.view().remains.len(), 1, "one remains record");
    assert!(
        left > 0.5 * organic,
        "the body became its remains: {left} of {organic}"
    );
    residuals(&fauna, &flora);
}

/// A lifespan of zero is no lifespan: the body stays.
#[test]
fn a_zero_median_is_immortal() {
    let world = plain(6, 2);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(short_lived(0.0));
    founder(&mut fauna, &world, 2, Founder::Blind);
    for _ in 0..200 {
        fauna.step(&world, &mut flora);
    }
    assert_eq!(fauna.view().animals.len(), 1);
}

/// Founders arrive at staggered ages: eight introduced together die at many different
/// ticks, spread over a good part of the lifespan, not as one cohort.
#[test]
fn founders_ages_at_death_are_spread_out() {
    let world = plain(10, 2);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(short_lived(6.0)); // 120 ticks
    for x in 1..9 {
        founder(&mut fauna, &world, x, Founder::Browser);
    }
    let mut deaths: Vec<u64> = Vec::new();
    for t in 1..=200u64 {
        let before = fauna.view().animals.len();
        fauna.step(&world, &mut flora);
        let after = fauna.view().animals.len();
        deaths.extend(std::iter::repeat_n(t, before - after));
    }
    assert_eq!(deaths.len(), 8, "all eight aged out: {deaths:?}");
    let mut distinct = deaths.clone();
    distinct.dedup();
    assert!(distinct.len() >= 5, "death ticks {deaths:?}");
    assert!(
        deaths.last().unwrap() - deaths.first().unwrap() >= 30,
        "spread over >= 30 of 120 ticks: {deaths:?}"
    );
}

/// The newborn draw (LIFESPAN-SPREAD): within the config's bounds, its median the kind's
/// median, a real spread that differs body to body, and a longer early tail than late one
/// (a senescence shape) on an explicit config. Deterministic in `(id, salt)`.
#[test]
fn the_newborn_draw_has_its_median_bounds_and_spread() {
    let life = LifeConfig { lifespan_shape: 6.0, lifespan_draw_min: 0.5, lifespan_draw_max: 1.4, ..LifeConfig::default() };
    let median = 100_000.0 * DT; // 100,000 ticks
    let n = 4000u64;
    let mut d: Vec<f64> = (0..n).map(|id| draw_lifespan_ticks(&life, median, id, 17, false) as f64 / 100_000.0).collect();
    assert!(d.iter().all(|&x| (0.5 - 1e-5..=1.4 + 1e-5).contains(&x)), "within [min, max] medians");
    d.sort_by(f64::total_cmp);
    let med = d[d.len() / 2];
    assert!((med - 1.0).abs() < 0.02, "median {med} medians");
    let mean = d.iter().sum::<f64>() / n as f64;
    let sd = (d.iter().map(|x| (x - mean) * (x - mean)).sum::<f64>() / n as f64).sqrt();
    assert!(sd > 0.1 && sd < 0.3, "a natural spread, not a point and not a flat band: sd {sd}");
    // Senescence: the 5 % quantile sits further below the median than the 95 % above it.
    let (q05, q95) = (d[(n / 20) as usize], d[(19 * n / 20) as usize]);
    assert!(1.0 - q05 > q95 - 1.0, "early tail {q05} vs late {q95}");
    let mut u = d.clone();
    u.dedup();
    assert!(u.len() > 3000, "bodies draw their own");
    assert_eq!(draw_lifespan_ticks(&life, median, 7, 9, false), draw_lifespan_ticks(&life, median, 7, 9, false));
    assert_ne!(draw_lifespan_ticks(&life, median, 7, 9, false), draw_lifespan_ticks(&life, median, 7, 10, false));
    assert_eq!(draw_lifespan_ticks(&life, 0.0, 3, 17, false), 0, "no median, no lifespan");
}

/// The arriving draw: a founder's remaining span is `(L − m)·U` for a steady population's
/// age, so it runs from almost nothing to almost `max − m` medians, it is never more than
/// `max − m`, and its mean is the length-biased mean residual `E[(L−m)²] / (2 E[L−m])`
/// over the newborn draw (sampled through the sim's own newborn draw).
#[test]
fn an_arriving_founder_has_a_steady_populations_remaining_life() {
    let life = LifeConfig { lifespan_shape: 6.0, lifespan_draw_min: 0.5, lifespan_draw_max: 1.4, arriving_age_min: 0.2, ..LifeConfig::default() };
    let median = 100_000.0 * DT;
    let n = 4000u64;
    let r: Vec<f64> = (0..n).map(|id| draw_lifespan_ticks(&life, median, id, 23, true) as f64 / 100_000.0).collect();
    assert!(r.iter().all(|&x| x <= 1.4 - 0.2 + 1e-5), "never more than max − m");
    assert!(r.iter().any(|&x| x < 0.05), "some founders are near their end");
    assert!(r.iter().any(|&x| x > 0.95), "some have nearly all their life ahead");
    let l: Vec<f64> = (0..n).map(|id| draw_lifespan_ticks(&life, median, id, 99, false) as f64 / 100_000.0 - 0.2).collect();
    let want = l.iter().map(|x| x * x).sum::<f64>() / (2.0 * l.iter().sum::<f64>());
    let mean = r.iter().sum::<f64>() / n as f64;
    assert!((mean - want).abs() < 0.03, "mean remaining {mean} vs length-biased {want}");
    // Old-age deaths are spread from the start: a tenth of the median in, a few percent are gone.
    let early = r.iter().filter(|&&x| x < 0.1).count() as f64 / n as f64;
    assert!(early > 0.03 && early < 0.2, "share gone by 0.1 median: {early}");
    assert_eq!(draw_lifespan_ticks(&life, median, 7, 9, true), draw_lifespan_ticks(&life, median, 7, 9, true));
}

/// A newborn gets its own lifespan at birth: hatchlings of one clutch each carry one, in
/// the newborn spread, and not the same one.
#[test]
fn a_newborn_gets_its_own_lifespan() {
    let (count, egg, incubation) = (3u32, 0.0035, 10u64);
    let world = plain(4, 2);
    let mut flora = Flora::new(FloraConfig::default());
    assert!(flora.deposit(
        Site { x: 1, y: 2, z: 0 },
        Deposit {
            kind: DepositKind::Litter,
            organic: 0.2,
            mineral: 0.004,
            energy: 0.4,
        }
    ));
    let mut c = FaunaConfig::placeholder();
    {
        let core = &mut c.founders[Founder::Blind.index()].core;
        core.reserve_cap = 1.0;
        core.reproduction = Reproduction {
            surplus_floor: 0.0005,
            surplus_hold_s: DT,
            birth_interval_s: 200.0 * DT,
            clutch_size: count,
            egg_organic: egg,
            incubation_s: incubation as f64 * DT,
            ..Reproduction::EGGS_PLACEHOLDER
        };
    }
    let median_ticks = (c.founder(Founder::Blind).core.lifespan_median_s / DT).round() as u64;
    let (lo, hi) = cubarium_voxel_fauna::lifespan_bounds(&c.life);
    let mut fauna = Fauna::new(c);
    let parent = founder(&mut fauna, &world, 1, Founder::Blind);
    for _ in 0..=incubation + 1 {
        fauna.step(&world, &mut flora);
    }
    let young: Vec<_> = fauna
        .view()
        .animals
        .iter()
        .filter(|a| a.id != parent)
        .copied()
        .collect();
    assert_eq!(young.len(), count as usize, "the clutch hatched");
    for a in &young {
        let t = a.lifespan_ticks as f64 / median_ticks as f64;
        assert!(
            (lo - 1e-3..=hi + 1e-3).contains(&t),
            "newborn lifespan {t} of the median, in the newborn draw's bounds"
        );
    }
    assert!(
        young
            .windows(2)
            .any(|w| w[0].lifespan_ticks != w[1].lifespan_ticks),
        "each drew its own"
    );
}

/// SUMMON-AGES: a young adult's remaining life is the newborn draw of the same `(id, salt)`
/// less its age at maturity (`arriving_age_min` medians), within a tick of rounding; never
/// under `lifespan_draw_min − arriving_age_min` medians (nor one tick); deterministic.
#[test]
fn a_young_adult_lives_a_newborns_draw_less_its_age_at_maturity() {
    use cubarium_voxel_fauna::draw_young_lifespan_ticks;
    let life = LifeConfig { lifespan_draw_min: 0.5, lifespan_draw_max: 1.5, arriving_age_min: 0.1, ..LifeConfig::default() };
    let median_s = 3600.0;
    let tick_s = 1.0 / f64::from(cubarium_voxel::TICK_HZ);
    let floor = ((life.lifespan_draw_min - life.arriving_age_min) * median_s / tick_s).floor() as u64;
    let roof = ((life.lifespan_draw_max - life.arriving_age_min) * median_s / tick_s).ceil() as u64;
    let m_ticks = life.arriving_age_min * median_s / tick_s;
    for id in 0..400u64 {
        let salt = id.wrapping_mul(7919) ^ 0xABCD;
        let young = draw_young_lifespan_ticks(&life, median_s, id, salt);
        assert_eq!(young, draw_young_lifespan_ticks(&life, median_s, id, salt), "deterministic");
        assert!((floor..=roof).contains(&young), "id {id}: {young} outside {floor}..={roof}");
        let newborn = draw_lifespan_ticks(&life, median_s, id, salt, false) as f64;
        assert!((young as f64 - (newborn - m_ticks)).abs() <= 1.0, "id {id}: young {young}, newborn {newborn}");
    }
    // Its age at maturity past the shortest newborn life: one tick, never zero.
    let old = LifeConfig { arriving_age_min: 5.0, ..life };
    assert_eq!(draw_young_lifespan_ticks(&old, median_s, 3, 4), 1);
    assert_eq!(draw_young_lifespan_ticks(&life, 0.0, 3, 4), 0, "no median, no lifespan");
}
