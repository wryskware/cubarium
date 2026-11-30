//! Independent FM3 tests derived from M3, stage 3 and section 6 of the shared-maps plan.
//! Time advances only through the public probe; no animal or water simulation runs.

use std::sync::Arc;

use crate::{Fauna, FaunaConfig, Founder, RouteGraph};
use cubarium_voxel::{Command, Config, Material, World};
use cubarium_voxel_flora::Site;

const V: f64 = 0.125;
const DT: f64 = 1.0 / 20.0;
const FOOT: Site = Site { x: 12, y: 1, z: 12 };

fn set(world: &mut World, x: u32, y: u32, z: u32, material: Material) {
    world.apply(Command::SetMaterial {
        x: i64::from(x),
        y,
        z,
        material,
    });
}

fn floor() -> World {
    let mut world = World::empty(Config {
        width: 24,
        depth: 24,
        height: 48,
        voxel_m: V,
        seed: 17,
        ..Config::default()
    });
    for z in 0..24 {
        for x in 0..24 {
            set(&mut world, x, 0, z, Material::Bedrock);
            set(&mut world, x, 1, z, Material::Rock);
        }
    }
    world
}

fn flood(world: &mut World, x: u32) {
    world.apply(Command::AddWater {
        x: i64::from(x),
        y: FOOT.y + 1,
        z: FOOT.z,
        volume_m3: V * V * V,
    });
    assert!(world.view().water_depth_m(i64::from(x), FOOT.y, FOOT.z) > V / 4.0);
}

fn config(period: u64) -> FaunaConfig {
    let mut config = FaunaConfig::default();
    config.teachers.route_water_every_s = period as f64 * DT;
    // Hand-set wade thresholds, independent of the tuned founder defaults.
    for phys in &mut config.founders {
        phys.aquatic = false;
        phys.wade_height_fraction = (V / 4.0) / phys.adult_height_m;
    }
    config
}

/// TICK-TAILS: the tests count ticks from a base set so that tick 1 (the prime's read) falls on
/// the water clock's phase (`cubarium_voxel::cadence::ROUTE_WATER`): the clock turns over a whole
/// period after it, as it did when the clock counted from the last read.
fn base(fauna: &Fauna) -> u64 {
    let every = cubarium_voxel::ticks_at_least_one(fauna.config().teachers.route_water_every_s);
    (cubarium_voxel::cadence::ROUTE_WATER % every + every - 1) % every
}

fn graph(fauna: &mut Fauna, world: &World, tick: u64, who: Founder) -> Arc<RouteGraph> {
    let at = base(fauna) + tick;
    fauna.probe_set_tick(at);
    fauna.probe_routes(&world.view(), who)
}

fn prime(fauna: &mut Fauna, world: &World, who: &[Founder]) {
    // Build, then take a shared dry read. The read's known time is tick 1.
    for tick in 0..=1 {
        for &f in who {
            assert!(
                graph(fauna, world, tick, f).face(FOOT).is_some(),
                "dry fixture, lineage {}",
                f.index()
            );
        }
    }
    assert!(
        fauna.route_stats().water_reads > 0,
        "fixture took a shared read"
    );
}

#[test]
fn configured_period_saves_reads_and_refreshes_on_time() {
    const PATH: &str = "fauna.teachers.route_water_every_s";
    let registry = crate::registry::registry();
    let row = registry
        .row_for(PATH)
        .expect("the water clock is registered");
    assert_eq!(row.unit, "s");
    assert!(row.range.contains(0.0), "zero is a supported clock");
    for period in [4, 9] {
        let mut c = config(0);
        registry
            .set(&mut c, PATH, toml::Value::Float(period as f64 * DT))
            .unwrap();
        let c: FaunaConfig = toml::from_str(&toml::to_string(&c).unwrap()).unwrap();
        assert_eq!(c.teachers.route_water_every_s, period as f64 * DT);
        let world = floor();
        let mut fauna = Fauna::new(c);
        let who = &Founder::ALL[..4];
        prime(&mut fauna, &world, who);
        let reads = fauna.route_stats().water_reads;
        for elapsed in 1..=2 * period {
            for &f in who {
                graph(&mut fauna, &world, 1 + elapsed, f);
            }
            assert_eq!(
                fauna.route_stats().water_reads - reads,
                elapsed / period,
                "configured period {period}, elapsed {elapsed}"
            );
        }
    }
}

#[test]
fn new_water_is_seen_on_the_next_read_and_lineages_take_separate_turns() {
    let period = 8;
    let mut world = floor();
    let mut fauna = Fauna::new(config(period));
    let who = &Founder::ALL[..4];
    prime(&mut fauna, &world, who);
    // Water appears just after the shared read, on a previously dry support face.
    flood(&mut world, FOOT.x);
    for tick in 2..1 + period {
        for &f in who {
            assert!(
                graph(&mut fauna, &world, tick, f).face(FOOT).is_some(),
                "before the clock, tick {tick}"
            );
        }
    }
    let mut masked = 0;
    for tick in 1 + period..1 + period + who.len() as u64 {
        let mut now_masked = 0;
        for &f in who {
            let g = graph(&mut fauna, &world, tick, f);
            now_masked += usize::from(g.face(FOOT).is_none());
            assert!(
                Arc::ptr_eq(&g, &graph(&mut fauna, &world, tick, f)),
                "one graph per tick"
            );
        }
        assert_eq!(
            now_masked - masked,
            1,
            "one lineage takes its turn at tick {tick}"
        );
        masked = now_masked;
    }
    assert_eq!(
        masked,
        who.len(),
        "all pending lineages caught up within their turns"
    );
}

#[test]
fn short_period_cannot_starve_later_lineages() {
    let period = 2;
    let mut world = floor();
    let mut fauna = Fauna::new(config(period));
    let who = &Founder::ALL[..4];
    prime(&mut fauna, &world, who);
    flood(&mut world, FOOT.x);
    // The read is due at 1 + period. Allow N further ticks, conservatively, so
    // this fails only beyond the stated age bound, regardless of turn ordering.
    let deadline = 1 + period + who.len() as u64;
    let mut caught_up = vec![false; who.len()];
    for tick in 2..=deadline {
        for (i, &f) in who.iter().enumerate() {
            caught_up[i] |= graph(&mut fauna, &world, tick, f).face(FOOT).is_none();
        }
    }
    assert!(
        caught_up.iter().all(|&seen| seen),
        "period {period}, deadline {deadline}: lineages that saw the flood: {caught_up:?}"
    );
}

#[test]
fn changing_the_queried_cohort_does_not_lose_pending_lineages() {
    let period = 8;
    let mut world = floor();
    let mut fauna = Fauna::new(config(period));
    let who = &Founder::ALL[..5];
    prime(&mut fauna, &world, &who[..3]);
    flood(&mut world, FOOT.x);
    for tick in 2..=1 + period + who.len() as u64 {
        // Stop querying one old lineage; introduce two others after the read is due.
        let cohort = if tick < 1 + period {
            &who[..3]
        } else {
            &who[1..]
        };
        for &f in cohort {
            graph(&mut fauna, &world, tick, f);
        }
    }
    let deadline = 1 + period + who.len() as u64;
    for &f in &who[1..] {
        assert!(
            graph(&mut fauna, &world, deadline, f).face(FOOT).is_none(),
            "present lineage {} was not stranded by cohort changes",
            f.index()
        );
    }
    // The newly queried lineages must also participate in subsequent reads.
    flood(&mut world, FOOT.x + 1);
    let second_deadline = deadline + period + (who.len() - 1) as u64;
    for tick in deadline + 1..=second_deadline {
        for &f in &who[1..] {
            graph(&mut fauna, &world, tick, f);
        }
    }
    for &f in &who[1..] {
        assert!(
            graph(&mut fauna, &world, second_deadline, f)
                .face(Site {
                    x: FOOT.x + 1,
                    ..FOOT
                })
                .is_none(),
            "lineage {} participates after joining the queried cohort",
            f.index()
        );
    }
}

#[test]
fn terrain_edit_forces_fresh_water_and_all_lineages_in_the_same_tick() {
    for threads in [1, 2] {
        let mut world = floor();
        let mut fauna = Fauna::new(config(100));
        fauna.set_pool_threads(threads);
        let who = &Founder::ALL[..4];
        prime(&mut fauna, &world, who);
        flood(&mut world, FOOT.x);
        // Even a late-in-tick edit must invalidate graphs already handed out.
        let reads = fauna.route_stats().water_reads;
        set(&mut world, 3, 2, 3, Material::Rock);
        fauna.probe_warm_routes(&world.view(), who);
        assert!(
            fauna.route_stats().water_reads > reads,
            "terrain requires an immediate read"
        );
        for &f in who {
            let g = graph(&mut fauna, &world, 1, f);
            assert!(
                g.face(FOOT).is_none(),
                "terrain invalidation bypasses the stagger for lineage {}",
                f.index()
            );
            let fresh = fauna
                .config()
                .walking_graph(&world.view(), fauna.config().founder(f));
            assert_eq!(
                g.differs_from(&fresh),
                None,
                "terrain is current in the edit tick"
            );
        }
    }
}

#[test]
fn zero_and_at_most_one_tick_match_the_every_tick_rule() {
    for seconds in [0.0, DT / 2.0, DT] {
        let mut c = config(0);
        c.teachers.route_water_every_s = seconds;
        let mut world = floor();
        let mut fauna = Fauna::new(c);
        let who = &Founder::ALL[..4];
        prime(&mut fauna, &world, who);
        for tick in 2..=4 {
            for &f in who {
                graph(&mut fauna, &world, tick, f);
            }
            let before: Vec<_> = who
                .iter()
                .map(|&f| graph(&mut fauna, &world, tick, f))
                .collect();
            flood(&mut world, FOOT.x + tick as u32 - 2);
            for (i, &f) in who.iter().enumerate() {
                assert!(
                    Arc::ptr_eq(&before[i], &graph(&mut fauna, &world, tick, f)),
                    "water added after a read keeps that tick's graph"
                );
            }
            for &f in who {
                let next = graph(&mut fauna, &world, tick + 1, f);
                let fresh = fauna
                    .config()
                    .walking_graph(&world.view(), fauna.config().founder(f));
                assert_eq!(
                    next.differs_from(&fresh),
                    None,
                    "seconds {seconds}, tick {}, lineage {}",
                    tick + 1,
                    f.index()
                );
                assert!(
                    next.face(Site {
                        x: FOOT.x + tick as u32 - 2,
                        ..FOOT
                    })
                    .is_none()
                );
            }
        }
    }
}

#[test]
fn dry_routes_stay_identical_across_clock_and_terrain_changes() {
    let mut world = floor();
    let c = config(7);
    let mut fauna = Fauna::new(c.clone());
    for tick in 0..=16 {
        if tick == 5 {
            set(&mut world, 11, 2, 12, Material::Rock);
        }
        if tick == 11 {
            set(&mut world, 11, 2, 12, Material::Air);
        }
        for &f in &Founder::ALL[..4] {
            let actual = graph(&mut fauna, &world, tick, f);
            let fresh = c.walking_graph(&world.view(), c.founder(f));
            assert_eq!(
                actual.differs_from(&fresh),
                None,
                "dry routes, tick {tick}, lineage {}",
                f.index()
            );
        }
    }
}

#[test]
fn negative_wade_depth_retains_per_tick_checks() {
    let world = floor();
    let mut fauna = Fauna::new(config(100));
    let f = Founder::ALL[0];
    // The registry rejects negative depths. Exercise the explicitly specified fallback
    // through the unit-test seam, without relaxing shipped config validation.
    Arc::make_mut(&mut fauna.core_mut().config).founders[f.index()].wade_height_fraction = -1.0;
    assert!(
        fauna
            .config()
            .founder(f)
            .wade_depth_m(&fauna.config().founder(f).adult_body())
            < 0.0
    );
    graph(&mut fauna, &world, 0, f);
    let checks = fauna.route_stats().checks;
    for tick in 1..=4 {
        let g = graph(&mut fauna, &world, tick, f);
        assert!(
            g.nodes().next().is_none(),
            "even dry water exceeds a negative wade depth"
        );
        assert_eq!(
            fauna.route_stats().checks - checks,
            tick,
            "fallback is checked every tick"
        );
        graph(&mut fauna, &world, tick, f);
        assert_eq!(
            fauna.route_stats().checks - checks,
            tick,
            "only once in that tick"
        );
    }
}
