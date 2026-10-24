//! **TEST-PASS (independent), FOUNDING-FAST-B: the founding's water, poured.** Wrysk
//! (2026-10-23): found without stepping the water; the closed cycle (water never made or
//! lost, the atmosphere a lumped store, the ledger balanced) still holds. The pour's claims
//! tested here: the opening shower falls on the faces the sky reaches and rain on rock runs
//! off to the perched basin it drains to (DIRECT-WETTING), which keeps it up to its spill, out
//! of the atmosphere and booked as rain; a roofed basin and a basin the connected lake floods
//! get nothing; a basin across the ring's seam fills like any other; the spring's stream
//! course (through a perched basin and out over its spill) stands under `stream_flood_m` on the flood map.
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

/// Water standing in a bowl's columns `xs` stands flat: from its first void row `floor_y`
/// up, each cell holds `clamp(h − rows below it, 0, 1)`, `h` the held volume over the
/// bowl's floor cells in rows (roofed columns included).
fn assert_flat(w: &World, name: &str, xs: &[i64], floor_y: u32, held_m3: f64) {
    let h = held_m3 / (xs.len() as f64 * 2.0 * CELL_M3);
    for &x in xs {
        for z in 0..2 {
            for y in floor_y..=10 {
                let want = (h - (y - floor_y) as f64).clamp(0.0, 1.0);
                let got = free(w, x, y, z);
                assert!((got - want).abs() < EPS, "{name} not flat at ({x}, {y}, {z}): {got}, a head of {h} rows wants {want}");
            }
        }
    }
}

/// **The shower falls on the faces the sky reaches; rain on rock runs off into the bowl it
/// drains to; a seam bowl fills like any other; a roof shields what is under it**
/// (DIRECT-WETTING). Four deep rock bowls on a 24-wide ring (bedrock row 0, the ground
/// between them floored at row 1 on it), none of which the shower can fill (the most any
/// is offered, 0.45 m³, stands under 4.8 of its 7 rows). Each wall is one column (2 sky
/// faces, 0.075 m³) topped at row 9 with a bowl on one side and the low ground on the
/// other; how a wall top's run-off divides between its sides is the routing's choice, so
/// each bowl is held only between its own floor's sky rain and that plus all the rain on
/// the rock that can drain to it:
///
/// - **A**, two columns wide, **across the seam** (`x = 23, 0`; walls 22 and 1): its 4 sky
///   floor cells catch 0.15 m³, its two wall tops add at most 0.15: [0.15, 0.30];
/// - **B**, four wide (walls 3 and 8): 8 floor cells, 0.30 m³, walls at most 0.15:
///   [0.30, 0.45]. A and B have the same two walls, so **whatever run-off B gets, the seam
///   bowl A gets too**: A − 0.15 = B − 0.30 (the split rule may be anything, but not one
///   that knows where the seam is);
/// - **C**, four wide (walls 10 and 15), roofed in the top row over its columns 13 and 14:
///   only its 2 open columns catch rain directly (0.15 m³); its walls and the roof (4 faces,
///   0.15 m³, which sheds into C or onto wall 15) add at most 0.30: [0.15, 0.45];
/// - **D**, two wide (walls 17 and 20), **roofed over its walls and floor** (row 11,
///   `x = 17..=20`): the roof sheds over its edges into the low ground at `x = 16` and 21,
///   no rock that can drain to D is open to the sky, so D holds nothing.
///
/// Each stands flat (C's roofed half at its open half's head). The low ground on the
/// bedrock keeps nothing (rock keeps none of the rain), so all that is placed is in A, B and
/// C; the sky pays exactly that, booked as rain, and the books still close.
#[test]
fn rain_on_rock_runs_off_into_its_bowl_a_seam_bowl_fills_like_any_other_and_a_roof_shields() {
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
    // D: walls at 17 and 20, interior 18..=19, a roof in the top row over 17..=20.
    fill(&mut w, &[17, 20], 1..=9, Material::Rock);
    fill(&mut w, &[18, 19], 1..=2, Material::Rock);
    fill(&mut w, &[17, 18, 19, 20], 11..=11, Material::Rock);

    let total = w.view().total_water_m3();
    let residual = w.view().total_residual();
    let sky = w.atmosphere_m3();
    let rain_in = w.view().ledger.rain_in;
    assert_eq!(all_free_m3(&w), 0.0, "the fixture starts dry");

    let got = pour(&mut w, true, &[]);

    let face = AREA_M2 * SHOWER_M;
    let wall = 2.0 * face;
    let got_a = held(&w, &[23, 0], 3..=10);
    let got_b = held(&w, &[4, 5, 6, 7], 3..=10);
    let got_c = held(&w, &[11, 12, 13, 14], 3..=10);
    let got_d = held(&w, &[18, 19], 3..=10);
    for (name, v, own, drains) in [
        ("seam bowl A", got_a, 4.0 * face, 2.0 * wall),
        ("bowl B", got_b, 8.0 * face, 2.0 * wall),
        ("half-roofed bowl C", got_c, 4.0 * face, 2.0 * wall + 4.0 * face),
    ] {
        assert!(v >= own - EPS, "{name} holds {v}, less than the {own} its own sky floor caught");
        assert!(v <= own + drains + EPS, "{name} holds {v}, more than its floor's {own} and all {drains} of rock rain that drains to it");
    }
    let (runoff_a, runoff_b) = (got_a - 4.0 * face, got_b - 8.0 * face);
    assert!((runoff_a - runoff_b).abs() < EPS, "the seam bowl's walls gave it {runoff_a}, the same walls gave B {runoff_b}");
    assert_eq!(got_d, 0.0, "the roofed bowl D holds {got_d}: no rain reaches it");

    assert_flat(&w, "A", &[23, 0], 3, got_a);
    assert_flat(&w, "B", &[4, 5, 6, 7], 3, got_b);
    assert_flat(&w, "C", &[11, 12, 13, 14], 3, got_c);

    let placed = got_a + got_b + got_c;
    assert!((all_free_m3(&w) - placed).abs() < EPS, "the pour wetted nothing outside the bowls: {} vs {placed}", all_free_m3(&w));
    assert!((got.poured_m3 - placed).abs() < EPS, "poured {} against {placed} placed", got.poured_m3);
    assert_eq!(got.basins_poured, 3, "A, B and C took water, D none");
    assert!((w.atmosphere_m3() - (sky - placed)).abs() < EPS, "the sky paid exactly what was placed");
    assert!((w.view().ledger.rain_in - rain_in - placed).abs() < EPS, "booked as rain");
    assert!((w.view().total_water_m3() - total).abs() < EPS, "no water made or lost");
    assert!((w.view().total_residual() - residual).abs() < EPS, "residual {} was {residual}", w.view().total_residual());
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
