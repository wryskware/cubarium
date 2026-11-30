//! Route caches must survive the simulation's read snapshot, while following its water.
use cubarium_voxel::{Command, Config, Material, WaterLend, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Founder, RouteTerrain};
use std::sync::Arc;

#[test]
fn read_snapshot_reuses_prepared_routes_and_follows_exact_crossings() {
    let c = Config {
        width: 12,
        depth: 6,
        height: 260,
        voxel_m: 0.25,
        ..Config::default()
    };
    let mut cells = vec![Material::Air; c.cells()];
    for z in 0..c.depth {
        for x in 0..c.width {
            cells[c.index(i64::from(x), 127, z)] = Material::Rock;
            cells[c.index(i64::from(x), 255, z)] = Material::Rock;
        }
    }
    let mut live = World::from_terrain(c, cells).unwrap();
    let mut config = FaunaConfig::default();
    // Every tick, as before FAUNA-MAPS M3: these checks hold the kept graph to a fresh build at
    // every read; the clock's staleness has its own tests (`route_water_clock_tests`).
    config.teachers.route_water_every_s = 0.0;
    let who = [Founder::Blind, Founder::Browser];
    for f in who {
        let p = &mut config.founders[f.index()];
        p.active = cubarium_voxel_fauna::Activity::Always;
        p.adult_height_m = 0.25;
        p.adult_width_m = 0.2;
        p.adult_length_m = 0.2;
        p.wade_height_fraction = 0.5;
        p.aquatic = false;
        p.amphibious = None;
    }
    let mut fauna = Fauna::new(config.clone());
    let initial: Vec<_> = who
        .iter()
        .map(|&f| fauna.probe_routes(&live.view(), f))
        .collect();
    let builds = fauna.route_stats().terrain_builds;
    let l0 = fauna.route_stats().l0_builds;
    assert_ne!(
        live.view().solid_cache_key(),
        live.clone().view().solid_cache_key(),
        "independent worlds still have distinct identities"
    );
    let mut read = live.clone_for_read();
    assert_eq!(live.view().solid_cache_key(), read.view().solid_cache_key());
    for (i, f) in who.into_iter().enumerate() {
        assert!(Arc::ptr_eq(
            &initial[i],
            &fauna.probe_routes(&read.view(), f)
        ));
    }
    let mut lend = WaterLend::default();
    let mut changed = false;
    for (stage, pour) in [0.0, 0.25, 0.25, 0.01].into_iter().enumerate() {
        // Threshold is 0.125 m. The first two pours leave the crossing open;
        // the last one closes it, above the first mask word.
        if pour > 0.0 {
            live.apply(Command::AddWater {
                x: 5,
                y: 128,
                z: 3,
                volume_m3: pour * live.config().voxel_m.powi(3),
            });
        }
        live.advance_tick();
        read.take_readable_from(&mut live, &mut lend);
        for (i, f) in who.into_iter().enumerate() {
            let graph = fauna.probe_routes(&read.view(), f);
            let view = read.view();
            let oracle = RouteTerrain::oracle_for_walking(
                &view,
                config.founder(f),
                config.route_clearance_m,
                config.route_line_clearance_m,
            );
            let mut keep = Vec::new();
            oracle.wadeable(&view, &mut keep);
            assert_eq!(
                graph.differs_from(&oracle.graph(&keep)),
                None,
                "stage {stage}"
            );
            if stage < 3 {
                assert!(
                    Arc::ptr_eq(&initial[i], &graph),
                    "unchanged crossing keeps its graph"
                );
            }
            changed |= initial[i].differs_from(&graph).is_some();
        }
        live.restore_water_from(&read, &mut lend, 1);
    }
    assert!(changed, "fixture actually closes a crossing");
    assert_eq!(fauna.route_stats().terrain_builds, builds);
    assert_eq!(fauna.route_stats().l0_builds, l0);
    live.apply(Command::SetMaterial {
        x: 6,
        y: 128,
        z: 3,
        material: Material::Rock,
    });
    live.advance_tick();
    read.take_readable_from(&mut live, &mut lend);
    for f in who {
        let got = fauna.probe_routes(&read.view(), f);
        let mut cold = Fauna::new(config.clone());
        assert_eq!(
            got.differs_from(&cold.probe_routes(&read.view(), f)),
            None,
            "after terrain edit"
        );
    }
    live.restore_water_from(&read, &mut lend, 1);
    for founder in who {
        assert!(fauna.apply(
            &live,
            cubarium_voxel_fauna::Command::IntroduceFounder {
                x: 2,
                z: 2,
                founder,
                stores: cubarium_voxel_fauna::StartingStores::FULL,
                heading_rad: 0.0,
            }
        ));
    }
    let mut sim = cubarium_voxel_sim::Sim::new(
        live,
        cubarium_voxel_flora::Flora::new(cubarium_voxel_flora::FloraConfig::default()),
        fauna,
        cubarium_voxel_sim::SimConfig {
            threads: 2,
            overlap: true,
            water_every: 1,
        },
        None,
    );
    // Ask on the live world immediately before the actual overlapped schedule.
    sim.with_layers_mut(|w, _, f| {
        for who in who {
            f.probe_routes(&w.view(), who);
        }
    });
    let before = sim.fauna().route_stats();
    for _ in 0..5 {
        sim.step();
    }
    assert!(
        sim.fauna().route_stats().checks > before.checks,
        "live bodies queried their routes in the overlapped schedule"
    );
    sim.with_layers_mut(|w, _, f| {
        for who in who {
            let got = f.probe_routes(&w.view(), who);
            let mut cold = Fauna::new(config.clone());
            assert_eq!(got.differs_from(&cold.probe_routes(&w.view(), who)), None);
        }
    });
    assert_eq!(
        sim.fauna().route_stats().terrain_builds,
        before.terrain_builds
    );
    assert_eq!(sim.fauna().route_stats().l0_builds, before.l0_builds);
}
