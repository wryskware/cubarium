//! RAISED-LAKES: a lake declared above the water table is the bowl's void below its level and
//! its spill, founded full by `hydrate`, kept by a sealed bed, fed by its own spring out of the
//! aquifer, and spills what tops it to the ground below; the books close throughout.
//!
//! Fixture (hand-worked, 0.25 m cells, a ring 24 × 16 × 4): low ground x 0..6 topped at row 2,
//! a plateau x 6..24 topped at row 10, and in it a bowl x 10..18 (every z) floored at row 6. The
//! bowl's void runs from row 7; at row 11 the water would spread over the plateau and fall off
//! its edge at x 5 to the low ground, so the bowl holds rows 7..=10: 8 × 4 × 4 = 128 cells.

use super::{RaisedLake, extent};
use crate::{Command, Config, Material, World};

const H: u32 = 16;
const CELL_M3: f64 = 0.25 * 0.25 * 0.25;

fn ground(x: u32) -> u32 {
    if x < 6 {
        2
    } else if (10..18).contains(&x) {
        6
    } else {
        10
    }
}

/// The fixture, its ground `top` material over rock (the bowl's floor row and the plateau's).
fn world_with(cfg: Config, top: Material) -> World {
    crate::fixture::shaped(cfg, |x, y, _| {
        let g = ground(x);
        if y > g {
            Material::Air
        } else if y == g && g > 2 {
            top
        } else {
            Material::Rock
        }
    })
}

fn still() -> Config {
    crate::fixture::ring(24, H, 4)
}

fn lake(level_y: u32) -> RaisedLake {
    RaisedLake {
        at: [14, 9, 1],
        level_y,
        sealed: true,
        feed_m3_per_s: 0.0,
    }
}

/// Fill rows `ys` of the bowl full, booked as user water.
fn fill_bowl(w: &mut World, ys: std::ops::RangeInclusive<u32>) {
    for x in 10..18 {
        for z in 0..4 {
            for y in ys.clone() {
                w.apply(Command::AddWater {
                    x,
                    y,
                    z,
                    volume_m3: CELL_M3,
                });
            }
        }
    }
}

fn bowl_m3(w: &World) -> f64 {
    let v = w.view();
    let mut s = 0.0;
    for x in 10..18 {
        for z in 0..4 {
            for y in 7..H {
                s += v.free_at(x, y, z);
            }
        }
    }
    s * CELL_M3
}

fn low_ground_m3(w: &World) -> f64 {
    let v = w.view();
    let mut s = 0.0;
    for x in 0..6 {
        for z in 0..4 {
            for y in 3..H {
                s += v.free_at(x, y, z);
            }
        }
    }
    s * CELL_M3
}

#[test]
fn the_lake_is_the_bowl_below_its_spill_or_its_level() {
    let w = world_with(still(), Material::Rock);
    let e = extent(&w, &lake(H)).expect("a bowl");
    assert_eq!((e.floor_y, e.level_y, e.spill_y), (7, 11, Some(11)));
    assert_eq!(e.cells.len(), 8 * 4 * 4);
    let c = w.config();
    assert!(e.cells.iter().all(|&i| {
        let (x, y, _) = c.coords(i);
        (10..18).contains(&x) && (7..11).contains(&y)
    }));
    // Declared below the spill: the rows under the level only, and no spill reached.
    let e = extent(&w, &lake(9)).expect("a bowl");
    assert_eq!((e.level_y, e.spill_y, e.cells.len()), (9, None, 8 * 4 * 2));
    // A cell in the rock is no lake.
    assert!(
        extent(
            &w,
            &RaisedLake {
                at: [14, 5, 1],
                ..lake(H)
            }
        )
        .is_none()
    );
}

#[test]
fn a_rim_cut_down_lowers_the_lake_to_the_cut() {
    let mut w = world_with(still(), Material::Rock);
    // A trench through the plateau from the bowl's side to its edge, rows 9 and 10.
    for x in 6..10 {
        for z in 0..4 {
            for y in 9..=10 {
                w.apply(Command::SetMaterial {
                    x,
                    y,
                    z,
                    material: Material::Air,
                });
            }
        }
    }
    let e = extent(&w, &lake(H)).expect("a bowl");
    assert_eq!(
        (e.level_y, e.spill_y, e.cells.len()),
        (9, Some(9), 8 * 4 * 2)
    );
}

#[test]
fn a_declaration_is_cut_to_its_spill_and_refuses_what_is_no_lake() {
    let mut w = world_with(still(), Material::Rock);
    let e = w.declare_raised_lake(lake(H)).expect("declared");
    assert_eq!(e.level_y, 11);
    assert_eq!(
        w.config().raised_lakes[0].level_y,
        11,
        "stored at its spill"
    );
    assert!(
        w.declare_raised_lake(RaisedLake {
            at: [14, 5, 1],
            ..lake(H)
        })
        .is_err(),
        "in rock"
    );
    assert!(
        w.declare_raised_lake(lake(7)).is_err(),
        "level at its floor"
    );
    assert!(
        w.declare_raised_lake(RaisedLake {
            feed_m3_per_s: -1.0,
            ..lake(H)
        })
        .is_err(),
        "negative feed"
    );
    assert_eq!(w.config().raised_lakes.len(), 1);
}

#[test]
fn toml_declarations_get_the_same_refusals_and_spill_clipping() {
    let read = |lake: RaisedLake| {
        let mut cfg = still();
        cfg.raised_lakes.push(lake);
        toml::from_str::<Config>(&toml::to_string(&cfg).unwrap())
            .unwrap()
            .raised_lakes
    };
    let mut w = world_with(still(), Material::Rock);
    for bad in [
        RaisedLake {
            at: [14, 5, 1],
            ..lake(H)
        },
        RaisedLake {
            at: [24, 9, 1],
            ..lake(H)
        },
        RaisedLake {
            at: [8, 12, 1],
            ..lake(H)
        },
        lake(7),
        RaisedLake {
            feed_m3_per_s: -1.0,
            ..lake(H)
        },
        RaisedLake {
            feed_m3_per_s: f64::NAN,
            ..lake(H)
        },
    ] {
        assert!(w.declare_raised_lake(bad).is_err());
        w.config.raised_lakes = read(bad);
        let err = super::validate_declarations(&mut w)
            .unwrap_err()
            .to_string();
        assert!(err.contains("world.raised_lakes[0]"), "{err}");
        w.config.raised_lakes.clear();
    }
    w.config.raised_lakes = read(lake(H));
    super::validate_declarations(&mut w).unwrap();
    assert_eq!(w.config().raised_lakes[0].level_y, 11);
}

#[test]
fn world_build_refuses_a_toml_lake_in_solid_ground_and_names_it() {
    let mut cfg = still();
    cfg.raised_lakes.push(RaisedLake {
        at: [0, 0, 0],
        ..lake(H)
    });
    let doc = toml::to_string(&cfg).unwrap();
    for build in [World::new, World::empty] {
        let cfg = toml::from_str(&doc).unwrap();
        let panic = std::panic::catch_unwind(|| build(cfg))
            .err()
            .expect("solid seed refused");
        let message = panic.downcast_ref::<String>().expect("constructor error");
        assert!(message.contains("world.raised_lakes[0]"), "{message}");
        assert!(message.contains("solid"), "{message}");
    }
}

#[test]
fn a_raised_lakes_floor_cannot_be_under_the_shared_water_table() {
    let mut cfg = still();
    cfg.initial_aquifer_head_m = 1.0;
    let mut w = world_with(cfg, Material::Rock);
    let low = RaisedLake {
        at: [2, 3, 1],
        level_y: 4,
        ..lake(H)
    };
    let err = w.declare_raised_lake(low).unwrap_err().to_string();
    assert!(err.contains("shared water table"), "{err}");
    assert!(w.config().raised_lakes.is_empty());
    w.config.raised_lakes.push(low);
    assert!(
        super::validate_declarations(&mut w)
            .unwrap_err()
            .to_string()
            .contains("shared water table")
    );
    w.config.raised_lakes.clear();
    w.declare_raised_lake(lake(H))
        .expect("the elevated bowl is above the table");
    // A live declaration checks the current head as well as the configured founding head.
    w.aquifer_m3 = w.config().aquifer_volume_for_head(2.0);
    assert!(
        w.declare_raised_lake(lake(H))
            .unwrap_err()
            .to_string()
            .contains("shared water table")
    );
}

#[test]
fn hydrate_founds_a_declared_lake_full_and_books_it() {
    let mut w = world_with(still(), Material::Soil);
    w.declare_raised_lake(lake(H)).unwrap();
    // 0.5 m over 6 m²: 3 m³, the lake's 2 first and the rest less than the low ground holds
    // under the plateau (192 cells, 3 m³), so no share stands over the bowl.
    let water = crate::recipe::Water {
        inventory_m: 0.5,
        ..crate::recipe::Water::DRY
    };
    let before = w.view().stored_m3();
    let inventory =
        water.inventory_m * f64::from(w.config().width * w.config().depth) * w.config().cell_area();
    let h = crate::hydrate::hydrate(&mut w, &water);
    let e = extent(&w, &lake(H)).unwrap();
    assert!(
        e.cells.iter().all(|&i| w.view().free[i] == 1.0),
        "every cell of the lake full"
    );
    assert!((h.raised_m3 - e.cells.len() as f64 * CELL_M3).abs() < 1e-12);
    assert!(
        bowl_m3(&w) - h.raised_m3 < 1e-12,
        "nothing stands over its level"
    );
    assert!(
        (w.view().stored_m3() - before - inventory).abs() < 1e-9,
        "founding places exactly the inventory"
    );
    assert!(w.view().total_residual().abs() < 1e-9);
}

#[test]
fn a_sealed_bed_keeps_its_water_and_an_open_one_soaks_it_up() {
    let run = |sealed: bool| {
        let mut w = world_with(still(), Material::Soil);
        w.declare_raised_lake(RaisedLake { sealed, ..lake(H) })
            .unwrap();
        fill_bowl(&mut w, 7..=9);
        let before = bowl_m3(&w);
        for _ in 0..200 {
            w.step_with(1);
        }
        assert!(
            w.view().total_residual().abs() < 1e-9,
            "sealed={sealed}: the books close"
        );
        (before, bowl_m3(&w))
    };
    let (before, after) = run(true);
    assert!(
        (after - before).abs() < 1e-12,
        "sealed: {before} -> {after}"
    );
    let (before, after) = run(false);
    assert!(
        after < before - CELL_M3,
        "open soil bed: {before} -> {after}"
    );
}

#[test]
fn a_fed_lake_draws_on_the_aquifer_to_its_floor_and_spills_to_the_ground_below() {
    let mut cfg = still();
    cfg.initial_aquifer_head_m = 0.5;
    // The stream's floor a little under the table: the feed may take only what stands over it.
    cfg.reentry_floor_head_m = 0.45;
    let mut w = world_with(cfg, Material::Rock);
    let floor = w.config().aquifer_volume_for_head(0.45);
    let spare = w.view().aquifer_m3 - floor;
    let fed = RaisedLake {
        feed_m3_per_s: 0.02,
        ..lake(H)
    };
    w.declare_raised_lake(fed).unwrap();
    fill_bowl(&mut w, 7..=9);
    let mut control = w.clone();
    control.config.raised_lakes[0].feed_m3_per_s = 0.0;
    // Compare with an unfed twin: initially dry rock also draws from the aquifer.
    // Leave room in the lake and measure before its spare store caps the feed.
    let rate_ticks = 10;
    let metered = fed.feed_m3_per_s * w.water_dt() * f64::from(rate_ticks);
    assert!(
        metered < spare,
        "fixture has room to measure the uncapped rate"
    );
    for _ in 0..rate_ticks {
        w.step_with(1);
        control.step_with(1);
    }
    let drawn = control.view().aquifer_m3 - w.view().aquifer_m3;
    let gained = bowl_m3(&w) - bowl_m3(&control);
    assert!(
        (drawn - metered).abs() < 1e-9,
        "feed draws at its declared rate: {drawn} vs {metered}"
    );
    assert!((gained - metered).abs() < 1e-9, "lake gains the feed: {gained} vs {metered}");
    fill_bowl(&mut w, 10..=10);
    let stores = |w: &World| w.view().stored_m3();
    let total = stores(&w);
    let mut least = f64::INFINITY;
    for _ in 0..600 {
        w.step_with(1);
        least = least.min(w.view().aquifer_m3);
    }
    assert!(least >= floor - 1e-12, "never under the stream's floor");
    assert!(
        w.view().aquifer_m3 < floor + spare,
        "the feed drew on the aquifer"
    );
    assert!(
        low_ground_m3(&w) > 0.0,
        "what topped the lake reached the low ground"
    );
    assert!((stores(&w) - total).abs() < 1e-9, "an internal transfer");
    assert!(w.view().total_residual().abs() < 1e-9);
}

#[test]
fn a_world_without_raised_lakes_writes_no_key_and_one_with_them_round_trips() {
    let doc = crate::savedoc::to_doc(&Config::default());
    assert!(!doc.windows(12).any(|b| b == b"raised_lakes"));
    let mut cfg = still();
    cfg.raised_lakes.push(RaisedLake {
        feed_m3_per_s: 1e-4,
        ..lake(11)
    });
    let (read, _) = crate::savedoc::from_doc_skipping(
        &crate::savedoc::to_doc(&cfg),
        &Config::default(),
        crate::config::SKIPPED_FIELDS,
    )
    .unwrap();
    assert_eq!(read.raised_lakes, cfg.raised_lakes);
    cfg.validate().expect("a declared lake passes the registry");
}

#[test]
fn the_direct_pour_leaves_a_sealed_soil_lake_standing_and_soaks_an_open_one() {
    let run = |sealed: bool| {
        let mut cfg = still();
        cfg.closed_water_budget = true;
        cfg.initial_atmosphere_m3 = 10.0;
        // A 6 mm shower: 72 sky cells × 1/16 m² catch 0.027 m³, under what the floor's soil row
        // takes (32 cells × 0.35 × 1/64 m³ = 0.175 m³).
        cfg.rain_m_per_s = 1e-4;
        cfg.climate.opening_min_s = 60.0;
        cfg.climate.shower.rate_r0 = 1.0;
        let mut w = world_with(cfg, Material::Soil);
        w.declare_raised_lake(RaisedLake { sealed, ..lake(H) })
            .unwrap();
        fill_bowl(&mut w, 7..=9);
        let before = bowl_m3(&w);
        crate::poured::pour(&mut w, true, &[]);
        assert!(
            w.view().total_residual().abs() < 1e-9,
            "sealed={sealed}: the books close"
        );
        (before, bowl_m3(&w))
    };
    let (before, after) = run(true);
    assert!(
        after >= before - 1e-12,
        "sealed: the shower only adds ({before} -> {after})"
    );
    let (before, after) = run(false);
    assert!(
        after < before,
        "open: its floor's soil takes some ({before} -> {after})"
    );
}
