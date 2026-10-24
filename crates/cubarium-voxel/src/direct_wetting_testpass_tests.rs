//! Independent requirement fixtures for the direct opening shower and running spring.
//! Geometry, shower amounts, and source rates are authored here; no world census or
//! tuned default is a test oracle.

use crate::{poured, Command, Config, Material, World};

const V: f64 = 0.25;
const EPS: f64 = 1e-11;

fn shower_config() -> Config {
    let mut c = Config {
        width: 4,
        height: 9,
        depth: 2,
        voxel_m: V,
        closed_water_budget: true,
        initial_atmosphere_m3: 10.0,
        initial_aquifer_head_m: 0.0,
        aquifer_porosity: 0.5,
        spring_k_m2_per_s: 0.0,
        reentry_m3_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        soil_layer_first_rows: 1,
        soil_layer_max: 4,
        ..Config::default()
    };
    c.climate.opening_min_s = 1.0;
    c.climate.shower.rate_r0 = 1.0;
    c.materials.soil.pore_capacity = 0.4;
    c.materials.soil.permeability_per_s = 4.0;
    c.materials.soil.field_capacity = 0.6;
    c.materials.soil.wilting_point = 0.1;
    c
}

fn soil_ground(c: Config, roof: bool) -> World {
    let mut w = World::empty(c);
    for z in 0..w.config().depth {
        for x in 0..w.config().width {
            w.apply(Command::SetMaterial {
                x: i64::from(x),
                y: 1,
                z,
                material: Material::Bedrock,
            });
            for y in 2..=3 {
                w.apply(Command::SetMaterial {
                    x: i64::from(x),
                    y,
                    z,
                    material: Material::Soil,
                });
            }
        }
        if roof {
            w.apply(Command::SetMaterial {
                x: 2,
                y: 6,
                z,
                material: Material::Bedrock,
            });
        }
    }
    w
}

fn books_close(w: &World, total_before: f64) {
    let v = w.view();
    assert!(
        (v.total_water_m3() - total_before).abs() < EPS,
        "pour changed total water"
    );
    assert!(
        v.total_residual().abs() < EPS,
        "total residual {}",
        v.total_residual()
    );
    assert!(
        v.water_residual().abs() < EPS,
        "world residual {}",
        v.water_residual()
    );
    assert!(
        v.atmosphere_residual().abs() < EPS,
        "sky residual {}",
        v.atmosphere_residual()
    );
    assert!(
        v.reservoir_residual().abs() < EPS,
        "reservoir residual {}",
        v.reservoir_residual()
    );
}

#[test]
fn the_direct_shower_wets_root_rows_by_its_amount_and_leaves_sheltered_ground_dry() {
    // A half retained row and one-and-a-half retained rows distinguish an amount-limited
    // shower from a constant moisture assignment, and exercise its deeper root row.
    for retained_rows in [0.5_f64, 1.5] {
        let mut c = shower_config();
        let field_capacity = c.materials.soil.field_capacity;
        c.rain_m_per_s =
            retained_rows * field_capacity * c.materials.soil.pore_capacity * c.voxel_m
                / (c.climate.opening_min_s * c.climate.shower.rate_r0);
        let mut w = soil_ground(c, true);
        let total = w.view().total_water_m3();
        poured::pour(&mut w, true, &[]);
        assert_eq!(w.tick(), 0, "direct wetting must not step the world");
        for z in 0..w.config().depth {
            for x in 0..w.config().width {
                // DIRECT-WETTING-2: the roof (one cell over x = 2 at both z, bedrock) keeps
                // none of its rain; it runs off both edges onto the ground at x = 1 and
                // x = 3, half a cell's rain to each of its four edge cells, and that ground
                // keeps it where it lands (draining soil takes all a minute passes).
                let rows = if x == 1 || x == 3 { 1.5 * retained_rows } else { retained_rows };
                for (y, row_from_top) in [(3, 0.0), (2, 1.0)] {
                    let expected = if x == 2 {
                        0.0
                    } else {
                        field_capacity * (rows - row_from_top).clamp(0.0, 1.0)
                    };
                    let actual = w.view().pore_at(i64::from(x), y, z);
                    assert!((actual - expected).abs() < EPS, "rain {retained_rows} retained rows, ground ({x},{y},{z}): {actual}, expected {expected}");
                }
            }
        }
        books_close(&w, total);
    }
}

#[test]
fn a_direct_shower_with_a_thin_sky_cannot_invent_root_water() {
    let mut c = shower_config();
    c.rain_m_per_s = 1.5 * c.materials.soil.pore_capacity * c.voxel_m;
    let top_pore_m3 =
        f64::from(c.width * c.depth) * c.voxel_volume() * c.materials.soil.pore_capacity;
    let affordable_fill = 0.2;
    c.initial_atmosphere_m3 = affordable_fill * top_pore_m3;
    let mut w = soil_ground(c, false);
    let total = w.view().total_water_m3();
    poured::pour(&mut w, true, &[]);
    for z in 0..w.config().depth {
        for x in 0..w.config().width {
            assert!((w.view().pore_at(i64::from(x), 3, z) - affordable_fill).abs() < EPS);
            assert!(w.view().pore_at(i64::from(x), 2, z).abs() < EPS);
        }
    }
    assert!(
        w.atmosphere_m3().abs() < EPS,
        "available rain was not delivered"
    );
    books_close(&w, total);
}

#[test]
fn shower_water_beyond_retained_root_capacity_recharges_the_aquifer() {
    let mut c = shower_config();
    let retained_row_m =
        c.materials.soil.field_capacity * c.materials.soil.pore_capacity * c.voxel_m;
    c.rain_m_per_s = 3.0 * retained_row_m;
    let expected_head_gain = retained_row_m / c.aquifer_porosity;
    let field_capacity = c.materials.soil.field_capacity;
    let mut w = soil_ground(c, false);
    let total = w.view().total_water_m3();
    let head_before = w.aquifer_head_m();
    poured::pour(&mut w, true, &[]);
    for z in 0..w.config().depth {
        for x in 0..w.config().width {
            for y in 2..=3 {
                assert!((w.view().pore_at(i64::from(x), y, z) - field_capacity).abs() < EPS);
            }
        }
    }
    assert!((w.aquifer_head_m() - head_before - expected_head_gain).abs() < EPS);
    books_close(&w, total);
}

fn spring_config(source_m3_per_s: f64) -> Config {
    let mut c = Config {
        width: 16,
        height: 12,
        depth: 2,
        voxel_m: V,
        closed_water_budget: true,
        initial_atmosphere_m3: 0.0,
        initial_aquifer_head_m: 0.25,
        spring_k_m2_per_s: 0.0,
        reentry_from_aquifer: true,
        reentry_m3_per_s: source_m3_per_s,
        reentry_floor_head_m: 0.0,
        evaporation_m_per_s: 0.0,
        film_retention_rock_m: 0.001,
        film_hold_m: 0.0001,
        ..Config::default()
    };
    c.core.enabled = false;
    c.climate.dry_season = false;
    c.pipes.enabled = true;
    c.pipes.manning_rock = 0.04;
    c
}

fn spring_shelf(source_m3_per_s: f64) -> World {
    shelf_with_config(spring_config(source_m3_per_s))
}

fn shelf_with_config(c: Config) -> World {
    let mut w = World::empty(c);
    for z in 0..2 {
        for x in 0..16 {
            w.apply(Command::SetMaterial {
                x,
                y: 1,
                z,
                material: Material::Rock,
            });
        }
        for x in 4..=11 {
            for y in 2..=5 {
                w.apply(Command::SetMaterial {
                    x,
                    y,
                    z,
                    material: Material::Rock,
                });
            }
        }
    }
    w.set_spring_cell(Some((6, 6, 0)));
    w
}

fn assert_running_course(w: &World) {
    assert_eq!(w.tick(), 0);
    for (x, y, z) in [(6, 6, 0), (5, 6, 0), (4, 6, 0), (3, 4, 0), (3, 2, 0)] {
        assert!(
            w.view().free_at(x, y, z) > 0.0,
            "dry course cell ({x},{y},{z})"
        );
    }
    assert_eq!(
        w.view().free_at(10, 6, 0),
        0.0,
        "off-course shelf was flooded"
    );
    let (qx, qz, _) = w.pipe_faces();
    assert!(
        qx.iter().chain(qz).any(|q| q.abs() > 0.0),
        "wet course has no pipe discharge"
    );
    let col = 5usize;
    assert!(
        qx[col] < 0.0,
        "shelf flow must run west toward its nearest lip"
    );
}

#[test]
fn the_direct_spring_has_real_water_along_its_course_at_tick_zero() {
    let mut w = spring_shelf(0.001);
    let total = w.view().total_water_m3();
    // Read actual water and momentum, independently of pour's flood-map estimates.
    poured::pour(&mut w, false, &[]);
    assert_running_course(&w);
    books_close(&w, total);
}

#[test]
fn the_sky_fed_direct_stream_pays_for_running_water_from_its_own_store() {
    let mut c = spring_config(0.001);
    c.reentry_from_aquifer = false;
    c.initial_aquifer_head_m = 0.0;
    c.initial_atmosphere_m3 = 1.0;
    c.climate.stream_floor_rh = 0.0;
    let mut w = shelf_with_config(c);
    let total = w.view().total_water_m3();
    let sky_before = w.atmosphere_m3();
    poured::pour(&mut w, false, &[]);
    assert_running_course(&w);
    let paid = sky_before - w.atmosphere_m3();
    assert!(paid > 0.0);
    assert!((paid - w.pooled_m3()).abs() < EPS);
    assert!((w.view().ledger.reentry_in - paid).abs() < EPS);
    books_close(&w, total);
}

#[test]
fn the_core_fed_direct_stream_seeps_and_pumps_its_water_without_stepping() {
    let mut c = spring_config(0.001);
    c.core.enabled = true;
    c.core.seep_per_pump = 2.0;
    c.core.reservoir_set_s = 1000.0;
    c.core.reservoir_cap_s = 1000.0;
    c.core.surge_per_pump = 0.0;
    c.core.dry_pump_share = 1.0;
    let mut w = shelf_with_config(c);
    let total = w.view().total_water_m3();
    assert_eq!(w.reservoir_m3(), 0.0, "fixture reservoir begins empty");
    poured::pour(&mut w, false, &[]);
    assert_running_course(&w);
    assert!(w.view().ledger.core_seep > 0.0);
    assert!((w.view().ledger.core_pumped - w.pooled_m3()).abs() < EPS);
    books_close(&w, total);
}

#[test]
fn a_core_return_surge_cannot_withdraw_more_than_the_course_receives() {
    let mut c = spring_config(0.001);
    c.core.enabled = true;
    c.core.seep_per_pump = 0.0;
    c.core.reservoir_set_s = 1.0;
    c.core.reservoir_cap_s = 1000.0;
    c.core.surge_per_pump = 2.0;
    c.core.surge_band_s = 10.0;
    let mut w = shelf_with_config(c);
    // A hand-authored initial reservoir, paid from the aquifer exactly as a seep
    // would be. Its stock exceeds the custom setpoint and enables a return surge.
    let held = w.aquifer_m3 * 0.5;
    w.aquifer_m3 -= held;
    w.reservoir_m3 += held;
    w.ledger.core_seep += held;
    let total = w.view().total_water_m3();
    books_close(&w, total);
    poured::pour(&mut w, false, &[]);
    assert_running_course(&w);
    let pumped = held - w.reservoir_m3();
    assert!(pumped > 0.0);
    assert!((pumped - w.pooled_m3()).abs() < EPS);
    assert!((w.view().ledger.core_pumped - pumped).abs() < EPS);
    books_close(&w, total);
}

#[test]
fn a_named_spring_with_no_source_does_not_paint_water_on_the_course() {
    let mut w = spring_shelf(0.0);
    let total = w.view().total_water_m3();
    poured::pour(&mut w, false, &[]);
    assert_eq!(w.pooled_m3(), 0.0);
    books_close(&w, total);
}
