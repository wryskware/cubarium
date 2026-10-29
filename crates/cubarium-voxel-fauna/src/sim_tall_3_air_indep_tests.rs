//! Test-only access to the air cache, before any lazy query can conceal missing prep.
use crate::{Activity, Command, EggSite, Fauna, FaunaConfig, Founder, Pose, StartingStores};
use cubarium_voxel::{Config, Material, World};
use std::sync::Arc;

fn fixture() -> World {
    let c = Config {
        width: 6,
        depth: 4,
        height: 136,
        voxel_m: 0.25,
        seed: 17,
        ..Config::default()
    };
    let mut cells = vec![Material::Air; c.cells()];
    for x in 0..c.width {
        for z in 0..c.depth {
            cells[c.index(i64::from(x), 2, z)] = Material::Rock;
            cells[c.index(i64::from(x), 127, z)] = Material::Rock;
        }
    }
    World::from_terrain(c, cells).unwrap()
}

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let flight = c.founder(Founder::Bellwing).flight.unwrap();
    // A second configurable flyer guards against hard-coding Bellwing's physiology.
    for (who, band) in [(Founder::Blind, 0.25), (Founder::Bellwing, 0.75)] {
        let p = &mut c.founders[who.index()];
        p.flight = Some(flight);
        p.flight.as_mut().unwrap().band_max_m = band;
        p.flight.as_mut().unwrap().egg_air_refresh_s = 10.0;
        p.egg_site = EggSite::Vine;
        p.active = Activity::Always;
        p.adult_width_m = 0.1;
        p.adult_length_m = 0.1;
        p.adult_height_m = 0.1;
    }
    c
}

#[test]
fn startup_vine_air_equals_lazy_for_the_present_lineages_band_on_found_and_load() {
    let world = fixture();
    for who in [Founder::Blind, Founder::Bellwing] {
        let c = config();
        let flight = c.founder(who).flight.unwrap();
        let mut found = Fauna::new(c.clone());
        assert!(found.apply(
            &world,
            Command::IntroduceAloft {
                pose: Pose {
                    x: 0.625,
                    z: 0.625,
                    y_m: 0.9,
                    heading_rad: 0.0
                },
                founder: who,
                stores: StartingStores::FULL,
            }
        ));
        let loaded = Fauna::load(&found.save()).unwrap();
        for mut ready in [found, loaded] {
            assert!(ready.core().open_air.is_none(), "cache starts cold");
            let before = ready.save();
            ready.prepare_routes(&world.view(), 1);
            assert_eq!(before, ready.save(), "preparation advances no saved state");
            let prepared = ready
                .core()
                .open_air_current(&flight)
                .expect("startup prepared the present vine nester");
            let lazy = Fauna::new(c.clone())
                .core_mut()
                .open_air(&world.view(), &flight);
            let mut open = 0;
            for x in 0..world.config().width {
                for z in 0..world.config().depth {
                    for y in 0..world.config().height {
                        let got = prepared.cell_is_open(x, y, z);
                        assert_eq!(
                            got,
                            lazy.cell_is_open(x, y, z),
                            "{} cell ({x},{y},{z})",
                            who.name()
                        );
                        open += usize::from(got);
                    }
                }
            }
            assert!(open > 0, "nonempty air fixture");
            assert_eq!(
                [5, 130].into_iter().any(|y| prepared.cell_is_open(0, y, 0)),
                who == Founder::Bellwing,
                "the configured bands have different membership"
            );
            let reused = ready.core_mut().open_air(&world.view(), &flight);
            assert!(
                Arc::ptr_eq(&prepared, &reused),
                "first lazy use retains prepared air"
            );
        }
    }
}

#[test]
fn no_vine_nester_founds_loads_and_prepares_without_an_air_cache() {
    let world = fixture();
    for population in [None, Some(Founder::Browser), Some(Founder::Bellwing)] {
        let mut c = config();
        c.founders[Founder::Bellwing.index()].egg_site = EggSite::Litter;
        let mut found = Fauna::new(c);
        if let Some(founder) = population {
            assert!(found.apply(
                &world,
                Command::IntroduceFounder {
                    x: 2,
                    z: 2,
                    founder,
                    stores: StartingStores::FULL,
                    heading_rad: 0.0,
                }
            ));
        }
        let saved = found.save();
        let loaded = Fauna::load(&saved).unwrap();
        for mut ready in [found, loaded] {
            let before = ready.save();
            ready.prepare_routes(&world.view(), 1);
            assert_eq!(ready.save(), before);
            assert!(
                ready.core().open_air.is_none(),
                "absent vine nester must not prepare air"
            );
        }
    }
}
