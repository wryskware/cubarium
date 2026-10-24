//! **TEST-PASS (independent), FOUNDING-FAST-B: the founding's water, poured.** Wrysk
//! (2026-10-23): found without stepping the water; the closed cycle (water never made or
//! lost, the atmosphere a lumped store, the ledger balanced) still holds. The pour's claims
//! tested here: a perched basin open to the sky gets min(its **sky** catchment × the opening
//! shower's depth, its room below the spill), out of the atmosphere and booked as rain; a
//! soil-floored basin and a basin the connected lake floods get nothing; a basin across the
//! ring's seam fills like any other; the spring's stream course (through a perched basin and
//! out over its spill) stands under `stream_flood_m` on the flood map.
//!
//! Expectations are worked by hand on tiny bedrock `World::empty` fixtures at 0.25 m cells
//! (a cell holds 1/64 m³, a ground cell catches rain on 1/16 m²). Every knob the pour reads
//! is set explicitly: a shower of 1 × R0 = 0.01 m/s over 60 s drops 0.6 m.

use super::pour;
use crate::{Command, Config, Material, World};

const V: f64 = 0.25;
const CELL_M3: f64 = V * V * V;
const AREA_M2: f64 = V * V;
/// 60 s × rate 1.0 × R0 0.01 m/s.
const SHOWER_M: f64 = 0.6;
/// Sums of a few dozen exact binary fractions: rounding only.
const EPS: f64 = 1e-12;

fn closed(width: u32) -> World {
    let mut cfg = Config {
        width,
        height: 12,
        depth: 2,
        voxel_m: V,
        closed_water_budget: true,
        initial_atmosphere_m3: 10.0,
        initial_aquifer_head_m: 0.0,
        rain_m_per_s: 0.01,
        evaporation_m_per_s: 0.0,
        ..Config::default()
    };
    cfg.climate.opening_min_s = 60.0;
    cfg.climate.shower.rate_r0 = 1.0;
    World::empty(cfg)
}

/// Fill columns `xs` (wrapping) over rows `ys`, both depths, with `m`.
fn fill(w: &mut World, xs: &[i64], ys: std::ops::RangeInclusive<u32>, m: Material) {
    for &x in xs {
        for z in 0..2 {
            for y in ys.clone() {
                w.apply(Command::SetMaterial { x, y, z, material: m });
            }
        }
    }
}

fn free(w: &World, x: i64, y: u32, z: u32) -> f64 {
    w.view().free_at(x, y, z)
}

/// Water standing in columns `xs`, rows `ys`, both depths, m³.
fn held(w: &World, xs: &[i64], ys: std::ops::RangeInclusive<u32>) -> f64 {
    let mut s = 0.0;
    for &x in xs {
        for z in 0..2 {
            for y in ys.clone() {
                s += free(w, x, y, z) * CELL_M3;
            }
        }
    }
    s
}

fn all_free_m3(w: &World) -> f64 {
    let c = w.config();
    (0..c.cells()).filter(|&i| !w.material[i].is_solid()).map(|i| w.free[i] * CELL_M3).sum()
}

/// **The shower falls on the ground the sky reaches, so a basin's share follows its sky
/// catchment** — not its floor area, not its whole catchment, not an even split. Three deep
/// rock bowls on a 24-wide ring (bedrock row 0, outside floor row 1), none of which the
/// shower can fill:
///
/// - **A**, two columns wide, **across the seam** (`x = 23, 0`): 4 sky cells, 0.15 m³;
/// - **B**, four wide: 8 sky cells, 0.30 m³;
/// - **C**, four wide with a roof over two of its columns: still 8 ground cells draining to
///   it, but only 4 the sky reaches: 0.15 m³, half of B although its floor is B's.
///
/// Each stands flat: A and B 2.4 rows deep (the same depth of rain over a floor its own
/// catchment), C 1.2 rows, its roofed half at the same head. Nothing else is wetted; the sky
/// pays exactly the 0.6 m³ poured, booked as rain, and the books still close.
#[test]
fn each_bowl_takes_the_rain_on_its_sky_catchment_and_a_seam_bowl_fills_like_any_other() {
    let mut w = closed(24);
    fill(&mut w, &(0..24).collect::<Vec<_>>(), 0..=0, Material::Rock);
    // A: walls at x = 22 and x = 1, floor raised to row 2, holds rows 3..=9, spills at 10.
    fill(&mut w, &[22, 1], 1..=9, Material::Rock);
    fill(&mut w, &[23, 0], 1..=2, Material::Rock);
    // B: walls at 3 and 8, interior 4..=7.
    fill(&mut w, &[3, 8], 1..=9, Material::Rock);
    fill(&mut w, &[4, 5, 6, 7], 1..=2, Material::Rock);
    // C: walls at 10 and 15, interior 11..=14, a roof in the top row over 13 and 14.
    fill(&mut w, &[10, 15], 1..=9, Material::Rock);
    fill(&mut w, &[11, 12, 13, 14], 1..=2, Material::Rock);
    fill(&mut w, &[13, 14], 11..=11, Material::Rock);

    let total = w.view().total_water_m3();
    let sky = w.atmosphere_m3();
    let rain_in = w.view().ledger.rain_in;
    assert_eq!(all_free_m3(&w), 0.0, "the fixture starts dry");

    let got = pour(&mut w, true, &[]);

    let (a, b, c) = (4.0 * AREA_M2 * SHOWER_M, 8.0 * AREA_M2 * SHOWER_M, 4.0 * AREA_M2 * SHOWER_M);
    let got_a = held(&w, &[23, 0], 3..=9);
    let got_b = held(&w, &[4, 5, 6, 7], 3..=9);
    let got_c = held(&w, &[11, 12, 13, 14], 3..=9);
    assert!((got_a - a).abs() < EPS, "seam bowl A holds {got_a}, its 4 sky cells caught {a}");
    assert!((got_b - b).abs() < EPS, "bowl B holds {got_b}, its 8 sky cells caught {b}");
    assert!((got_c - c).abs() < EPS, "half-roofed bowl C holds {got_c}: only its 4 sky cells catch rain ({c})");

    // Flat heads: whole rows from the floor, the last part-filled evenly, roofed half included.
    for z in 0..2 {
        for (xs, full, part, frac) in
            [(&[23i64, 0][..], 3..=4, 5, 0.4), (&[4, 5, 6, 7][..], 3..=4, 5, 0.4), (&[11, 12, 13, 14][..], 3..=3, 4, 0.2)]
        {
            for &x in xs {
                for y in full.clone() {
                    assert!((free(&w, x, y, z) - 1.0).abs() < EPS, "({x}, {y}, {z}) full");
                }
                assert!((free(&w, x, part, z) - frac).abs() < EPS, "({x}, {part}, {z}) at {frac}: {}", free(&w, x, part, z));
                assert_eq!(free(&w, x, part + 1, z), 0.0, "nothing over the head at ({x}, {}, {z})", part + 1);
            }
        }
    }

    let want = a + b + c;
    assert!((got.poured_m3 - want).abs() < EPS, "poured {} against {want}", got.poured_m3);
    assert_eq!(got.basins_poured, 3);
    assert!((all_free_m3(&w) - want).abs() < EPS, "the pour wetted nothing outside the bowls");
    assert!((w.atmosphere_m3() - (sky - want)).abs() < EPS, "the sky paid exactly the pour");
    assert!((w.view().ledger.rain_in - rain_in - want).abs() < EPS, "booked as rain");
    assert!((w.view().total_water_m3() - total).abs() < EPS, "no water made or lost");
    assert!(w.view().total_residual().abs() < EPS, "residual {}", w.view().total_residual());
}

/// **What the pour leaves alone, and what it tops up.** On a 24-wide ring with a lake joined
/// to the aquifer (a floor drain) standing at row 6:
///
/// - **L**, a rock bowl floored at row 2 under that level, is the lake's (`hydrate` floods
///   it): the pour gives it nothing, or it would be filled twice;
/// - **S**, a bowl over the lake floored on **soil perched on rock** (DIRECT-WETTING-2:
///   soil over rock holds a pool once it is wet): its 4 sky cells' 0.15 m³ first fill the
///   soil row to saturation, then stand; it holds less than that (two rows of 4 cells and
///   the soil), so it ends full to its spill with its soil saturated, the rest aloft;
/// - **R**, a rock bowl over the lake (rows 7..=8, spill 9) already half a row wet, is
///   topped up to its spill and no higher: its 4 sky cells would catch 0.15 m³, but only
///   the 0.09375 m³ of room left is poured, and the rest **stays in the sky**.
///
/// The residual the books had before the pour is the one they have after.
#[test]
fn the_lakes_bowl_gets_nothing_a_perched_soil_bowl_soaks_then_fills_and_a_wet_rock_bowl_tops_up() {
    let mut w = closed(24);
    fill(&mut w, &(0..24).collect::<Vec<_>>(), 0..=0, Material::Rock);
    // L: walls 1 and 5 to row 6, interior 2..=4 floored at row 2.
    fill(&mut w, &[1, 5], 1..=6, Material::Rock);
    fill(&mut w, &[2, 3, 4], 1..=1, Material::Rock);
    // R: walls 7 and 10 to row 8, interior 8..=9 floored at row 7.
    fill(&mut w, &[7, 10], 1..=8, Material::Rock);
    fill(&mut w, &[8, 9], 1..=6, Material::Rock);
    // S: walls 12 and 15 to row 8, interior 13..=14 on rock to row 5 and soil at row 6.
    fill(&mut w, &[12, 15], 1..=8, Material::Rock);
    fill(&mut w, &[13, 14], 1..=5, Material::Rock);
    fill(&mut w, &[13, 14], 6..=6, Material::Soil);
    w.lake_drain = vec![(20, 1, 0)];
    w.lake_datum_y = Some(6);
    // R's floor row half wet, booked.
    for x in [8, 9] {
        for z in 0..2 {
            let took = w.apply(Command::AddWater { x, y: 7, z, volume_m3: 0.5 * CELL_M3 });
            assert!((took - 0.5 * CELL_M3).abs() < EPS);
        }
    }

    let total = w.view().total_water_m3();
    let residual = w.view().total_residual();
    let sky = w.atmosphere_m3();
    let rain_in = w.view().ledger.rain_in;
    let pore_before = w.pore_m3();
    let aquifer_before = w.aquifer_m3;

    let got = pour(&mut w, true, &[]);

    let room = 8.0 * CELL_M3 - 4.0 * 0.5 * CELL_M3;
    assert!(room < 4.0 * AREA_M2 * SHOWER_M, "the fixture's R is offered more than it holds");
    for z in 0..2 {
        for x in [8, 9] {
            for y in 7..=8 {
                assert!((free(&w, x, y, z) - 1.0).abs() < EPS, "R full at ({x}, {y}, {z}): {}", free(&w, x, y, z));
            }
            assert_eq!(free(&w, x, 9, z), 0.0, "nothing over R's spill at ({x}, 9, {z})");
        }
    }
    assert_eq!(held(&w, &[2, 3, 4], 2..=11), 0.0, "the lake's bowl L is not poured into");
    // S: four soil cells (row 6) under 8 cells of pool (rows 7..=8), spill at 9.
    let soil_room = 4.0 * CELL_M3 * w.config().materials.pore_capacity(Material::Soil);
    let s_room = 8.0 * CELL_M3 + soil_room;
    assert!(s_room < 4.0 * AREA_M2 * SHOWER_M, "the fixture's S is offered more than it holds");
    for z in 0..2 {
        for x in [13, 14] {
            assert!((w.view().pore_at(x, 6, z) - 1.0).abs() < EPS, "S's perched soil saturated at ({x}, 6, {z})");
            for y in 7..=8 {
                assert!((free(&w, x, y, z) - 1.0).abs() < EPS, "S full at ({x}, {y}, {z}): {}", free(&w, x, y, z));
            }
            assert_eq!(free(&w, x, 9, z), 0.0, "nothing over S's spill at ({x}, 9, {z})");
        }
    }
    let ground_rain = w.pore_m3() - pore_before + w.aquifer_m3 - aquifer_before;
    assert!((ground_rain - soil_room).abs() < EPS, "the ground took S's soil room: {ground_rain}");
    let poured = room + s_room;
    assert!((got.poured_m3 - poured).abs() < EPS, "pool and ground rain are both counted");
    assert_eq!(got.basins_poured, 2);
    assert!((w.atmosphere_m3() - (sky - poured)).abs() < EPS, "the excess stays aloft: sky {} of {sky}", w.atmosphere_m3());
    assert!((w.view().ledger.rain_in - rain_in - poured).abs() < EPS, "booked as rain");
    assert!((w.view().total_water_m3() - total).abs() < EPS, "no water made or lost");
    assert!((w.view().total_residual() - residual).abs() < EPS, "residual {} was {residual}", w.view().total_residual());
}

/// **The stream's course runs through a perched basin and out over its spill.** A spring on
/// a shelf (rows 2..=7, `x = 4..=9`) runs east to the nearest lip and falls into a rock bowl
/// (`x = 10..=12`, rows 4..=5, spill 6, its east wall `x = 13` topped at row 5); the stream
/// leaves over that wall and falls to the ring's floor (row 2). The faces it crosses — the
/// spring's, the run to the lip, the wall top it spills across and the floor it lands on (with
/// their neighbours across the depth) — stand under `stream_flood_m`; the far end of the
/// shelf and the far floor under nothing. A course that stopped in the basin would leave the
/// wall top and the landing dry.
#[test]
fn the_stream_leaves_a_perched_basin_over_its_spill_and_runs_on() {
    let mut w = closed(24);
    let s = 0.07;
    let mut cfg = w.config().clone();
    cfg.founding.stream_flood_m = s;
    cfg.founding.flood_margin_m = 0.05;
    w = World::empty(cfg);
    fill(&mut w, &(0..24).collect::<Vec<_>>(), 0..=1, Material::Rock);
    fill(&mut w, &[4, 5, 6, 7, 8, 9], 2..=7, Material::Rock);
    fill(&mut w, &[10, 11, 12], 2..=3, Material::Rock);
    fill(&mut w, &[13], 2..=5, Material::Rock);
    w.set_spring_cell(Some((8, 8, 0)));

    // Support faces, (x, solid y, z).
    let on = [(8, 7, 0), (9, 7, 0), (7, 7, 0), (13, 5, 0), (13, 5, 1), (14, 1, 0), (14, 1, 1)];
    let off = [(5, 7, 0), (5, 7, 1), (20, 1, 0), (2, 1, 1)];
    let faces: Vec<_> = on.iter().chain(&off).copied().collect();
    let got = pour(&mut w, false, &faces);
    for (k, f) in faces.iter().enumerate() {
        let want = if k < on.len() { s } else { 0.0 };
        assert_eq!(got.wettest[k], want, "face {f:?}");
    }
    // The bowl's floor is on the map too (its spill head, at least the stream's).
    let bowl = pour(&mut w, false, &[(11, 3, 1)]);
    assert!(bowl.wettest[0] >= 2.0 * V, "the bowl floor stands under its spill: {}", bowl.wettest[0]);
}
