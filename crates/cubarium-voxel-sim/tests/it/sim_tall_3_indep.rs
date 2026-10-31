//! Independent behavioral checks: small terrain, explicit bodies, cold route controls.
use cubarium_voxel::{Command as Terrain, Config, Material, WaterLend, World};
use cubarium_voxel_fauna::{
    Actions, Activity, Command, EggSite, Fauna, FaunaConfig, Founder, Pose, RouteGraph, Scripted,
    StartingStores,
};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::{Sim, SimConfig};
use std::sync::Arc;

const V: f64 = 0.25;
const WALKERS: [Founder; 2] = [Founder::Blind, Founder::Browser];

fn physiology() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.route_clearance_m = 0.0;
    c.route_line_clearance_m = 0.0;
    // Every tick, as before FAUNA-MAPS M3: these checks hold the kept graph to a fresh build at
    // every read; the clock's staleness has its own tests (`route_water_clock_tests`).
    c.teachers.route_water_every_s = 0.0;
    for f in WALKERS.into_iter().chain([Founder::Bellwing]) {
        let p = &mut c.founders[f.index()];
        p.active = Activity::Always;
        p.adult_length_m = 0.2;
        p.adult_width_m = 0.2;
        p.adult_height_m = V;
        p.step_up_m = 0.0;
        p.step_down_m = 0.0;
        p.aquatic = false;
        p.amphibious = None;
        p.glider = None;
        p.wade_height_fraction = 0.5;
        p.cruise_body_lengths_per_s = 1.0;
    }
    let wide = &mut c.founders[Founder::Browser.index()];
    wide.adult_width_m = 0.6;
    wide.adult_length_m = 0.6;
    let flyer = &mut c.founders[Founder::Bellwing.index()];
    flyer.egg_site = EggSite::Vine;
    flyer.flight.as_mut().unwrap().band_max_m = 1.0;
    c
}

fn world(height: u32, floors: &[u32]) -> World {
    world_sized(12, 6, height, floors)
}

fn world_sized(width: u32, depth: u32, height: u32, floors: &[u32]) -> World {
    let c = Config {
        width,
        depth,
        height,
        voxel_m: V,
        seed: 31,
        ..Config::default()
    };
    let mut cells = vec![Material::Air; c.cells()];
    for &y in floors {
        for x in 0..c.width {
            for z in 0..c.depth {
                cells[c.index(i64::from(x), y, z)] = Material::Rock;
            }
        }
    }
    World::from_terrain(c, cells).unwrap()
}

fn set(w: &mut World, x: i64, y: u32, z: u32, material: Material) {
    w.apply(Terrain::SetMaterial { x, y, z, material });
}

fn cold(w: &World, c: &FaunaConfig, who: Founder) -> Arc<RouteGraph> {
    // A new owner has neither L0 annotations nor exported graphs from earlier queries.
    Fauna::new(c.clone()).probe_routes(&w.view(), who)
}

fn matches_cold(f: &mut Fauna, w: &World, c: &FaunaConfig, label: &str) {
    for who in WALKERS {
        let got = f.probe_routes(&w.view(), who);
        assert_eq!(
            got.differs_from(&cold(w, c, who)),
            None,
            "{label}: {}",
            who.name()
        );
    }
}

fn matches_expected(f: &mut Fauna, w: &World, expected: &[Arc<RouteGraph>; 2], label: &str) {
    for (who, want) in WALKERS.into_iter().zip(expected) {
        let got = f.probe_routes(&w.view(), who);
        assert_eq!(got.differs_from(want), None, "{label}: {}", who.name());
    }
}

#[test]
fn snapshot_routes_follow_digs_builds_doors_and_piles_before_and_after_refresh() {
    let c = physiology();
    let mut live = world_sized(8, 4, 140, &[2, 129]);
    let mut read = live.clone_for_read();
    let mut f = Fauna::new(c.clone());
    let mut lend = WaterLend::default();
    let mut previous = WALKERS.map(|who| cold(&live, &c, who));
    matches_expected(&mut f, &read, &previous, "initial read");
    for floor in [2, 129] {
        for material in [
            Material::StoneWall,
            Material::Air,
            Material::Door,
            Material::Air,
            Material::DirtPile,
            Material::Air,
        ] {
            set(&mut live, 5, floor + 1, 3, material);
            // One fresh lazy build per lineage on this terrain. The held read keeps
            // the previous oracle until refresh; the live and refreshed read use this one.
            let current = WALKERS.map(|who| cold(&live, &c, who));
            assert!(
                previous[0].differs_from(&current[0]).is_some(),
                "fixture edit {material:?} at {floor} changes routes"
            );
            matches_expected(&mut f, &read, &previous, "held snapshot before live query");
            matches_expected(&mut f, &live, &current, "edited live");
            matches_expected(&mut f, &read, &previous, "held snapshot after live query");
            live.advance_tick();
            read.take_readable_from(&mut live, &mut lend);
            matches_expected(&mut f, &read, &current, "refreshed snapshot");
            live.restore_water_from(&read, &mut lend, 1);
            matches_expected(&mut f, &live, &current, "restored live");
            previous = current;
        }
    }
}

#[test]
fn snapshot_water_crossings_respect_below_equal_above_and_drain() {
    let c = physiology();
    for floor in [2, 127, 129] {
        let mut live = world(140, &[floor]);
        let mut read = live.clone_for_read();
        let mut f = Fauna::new(c.clone());
        let mut lend = WaterLend::default();
        let dry = cold(&live, &c, Founder::Blind);
        matches_cold(&mut f, &read, &c, "dry");
        let threshold = c
            .founder(Founder::Blind)
            .wade_depth_m(&c.founder(Founder::Blind).adult_body());
        let mut depth = 0.0;
        for target in [threshold - V / 64.0, threshold, threshold + V / 64.0, 0.0] {
            let volume_m3 = (target - depth).abs() * V * V;
            if target > depth {
                live.apply(Terrain::AddWater {
                    x: 5,
                    y: floor + 1,
                    z: 3,
                    volume_m3,
                });
            } else {
                live.apply(Terrain::RemoveWater {
                    x: 5,
                    y: floor + 1,
                    z: 3,
                    volume_m3,
                });
            }
            depth = target;
            // Water masks are checked on the next world tick, just as in the schedule.
            live.advance_tick();
            matches_cold(&mut f, &read, &c, "held water");
            read.take_readable_from(&mut live, &mut lend);
            matches_cold(&mut f, &read, &c, "refreshed water");
            let graph = f.probe_routes(&read.view(), Founder::Blind);
            assert_eq!(
                dry.differs_from(&graph).is_some(),
                target > threshold,
                "crossing at floor {floor}, depth {target}, threshold {threshold}"
            );
            live.restore_water_from(&read, &mut lend, 1);
            matches_cold(&mut f, &live, &c, "restored water");
        }
    }
}

#[test]
fn independent_clones_with_equal_versions_cannot_alias_different_routes() {
    let c = physiology();
    let mut a = world(140, &[2, 127]);
    let mut b = a.clone();
    set(&mut a, 3, 3, 2, Material::StoneWall);
    set(&mut b, 8, 128, 3, Material::DirtPile);
    assert_eq!(
        a.terrain_version(),
        b.terrain_version(),
        "same-version collision fixture"
    );
    assert!(
        cold(&a, &c, Founder::Blind)
            .differs_from(&cold(&b, &c, Founder::Blind))
            .is_some()
    );
    let mut f = Fauna::new(c.clone());
    for w in [&a, &b, &a, &b] {
        matches_cold(&mut f, w, &c, "independent terrain");
    }
}

#[test]
fn overlapped_and_chained_schedules_match_routes_and_each_animal_at_every_tick() {
    let c = physiology();
    let w = world(20, &[2]);
    let mut f = Fauna::new(c.clone());
    f.set_births_enabled(false);
    for (i, founder) in WALKERS.into_iter().enumerate() {
        assert!(f.apply(
            &w,
            Command::IntroduceFounder {
                x: 2 + i as i64 * 4,
                z: 2,
                founder,
                stores: StartingStores::FULL,
                heading_rad: 1.0,
            }
        ));
    }
    assert!(f.apply(
        &w,
        Command::IntroduceAloft {
            pose: Pose {
                x: 1.0,
                z: 1.0,
                y_m: 1.25,
                heading_rad: 1.0
            },
            founder: Founder::Bellwing,
            stores: StartingStores::FULL,
        }
    ));
    let initial: Vec<_> = f.view().animals.iter().map(|a| a.pose).collect();
    let mut chained = Sim::ambient(
        w.clone(),
        Flora::new(FloraConfig::default()),
        f.clone(),
        SimConfig {
            threads: 2,
            overlap: false,
            water_every: 1,
        },
    );
    let mut overlap = Sim::ambient(
        w,
        Flora::new(FloraConfig::default()),
        f,
        SimConfig {
            threads: 2,
            overlap: true,
            water_every: 1,
        },
    );
    // Cloning intentionally drops controllers. Install the same explicit drive in both.
    for sim in [&mut chained, &mut overlap] {
        sim.with_layers_mut(|_, _, f| {
            let ids: Vec<_> = f.view().animals.iter().map(|a| a.id).collect();
            for id in ids {
                assert!(
                    f.set_controller(
                        id,
                        Box::new(
                            Scripted::new(vec![Actions {
                                forward: 0.75,
                                turn: 0.0,
                                feed: 0.0
                            }])
                            .lifting(0.0)
                        )
                    )
                );
            }
        });
    }
    for tick in 0..8 {
        // Equal terrain edits exercise invalidation inside the real read-copy schedule.
        if tick == 3 || tick == 5 {
            for sim in [&mut chained, &mut overlap] {
                sim.with_layers_mut(|w, _, _| {
                    set(
                        w,
                        6,
                        3,
                        2,
                        if tick == 3 {
                            Material::DirtPile
                        } else {
                            Material::Air
                        },
                    )
                });
            }
        }
        chained.step();
        overlap.step();
        assert_eq!(
            chained.fauna().view().animals,
            overlap.fauna().view().animals,
            "animal state at tick {tick}"
        );
        assert_eq!(
            chained.fauna().view().ledger,
            overlap.fauna().view().ledger,
            "ledger at tick {tick}"
        );
        assert_eq!(chained.world(), overlap.world(), "world at tick {tick}");
        let mut routes = Vec::new();
        for sim in [&mut chained, &mut overlap] {
            sim.with_layers_mut(|w, _, f| {
                matches_cold(f, w, &c, "per-tick routes");
                routes.push(WALKERS.map(|who| f.probe_routes(&w.view(), who)));
            });
        }
        for (a, b) in routes[0].iter().zip(&routes[1]) {
            assert_eq!(a.differs_from(b), None, "schedule routes at tick {tick}");
        }
    }
    for (a, start) in overlap.fauna().view().animals.iter().zip(initial) {
        assert_ne!(a.pose, start, "fixture: animal {} actually travels", a.id);
    }
}
