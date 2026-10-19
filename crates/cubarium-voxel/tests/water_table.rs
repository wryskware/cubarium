//! WATER-TABLE (2026-10-18): the saturated zone by rule, and the water books through a long
//! run with rain, a dry spell and roots drinking.
//!
//! Fixtures are `World::empty` plus `SetMaterial`. Where a test needs the head to hold still
//! while water moves against it, `aquifer_porosity` is made large (a fixture value, as in
//! `tests/boundary.rs`): the claims are about where the head is, not about how much a metre
//! of it costs. Nothing here pins a tuned number or a world hash.

use cubarium_voxel::{Command, Config, Material, World, water};

/// `width × depth` columns of bedrock floor, soil in rows `1..=top`, air above.
fn slab(width: u32, depth: u32, height: u32, top: u32, porosity: f64, head_m: f64) -> World {
    let mut w = World::empty(Config {
        width,
        height,
        depth,
        voxel_m: 0.125,
        seed: 31,
        aquifer_porosity: porosity,
        initial_aquifer_head_m: head_m,
        ..Config::default()
    });
    for x in 0..width as i64 {
        for z in 0..depth {
            for y in 1..=top {
                w.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// One soil cell's pore capacity, m³.
fn unit(w: &World) -> f64 {
    w.config().materials.pore_capacity(Material::Soil) * w.config().voxel_volume()
}

/// The rows whose centres lie at or below `head_m`.
fn rows_under(w: &World, head_m: f64) -> u32 {
    ((head_m / w.config().voxel_m - 0.5).floor() + 1.0).max(0.0) as u32
}

/// **A cell below the head reads saturated** and one above it does not: after one water
/// table step, every soil cell whose centre is under the head is full, without the step
/// having been run once per cell's worth of transfer.
#[test]
fn a_cell_below_the_head_reads_saturated() {
    let head = 0.5;
    let mut w = slab(3, 2, 16, 8, 1e4, head);
    let band = rows_under(&w, head);
    assert!(band >= 3 && band < 8, "fixture: the head cuts the slab ({band} rows)");
    water::water_table(&mut w, 1);
    let v = w.view();
    for x in 0..3 {
        for z in 0..2 {
            for y in 1..band {
                assert_eq!(v.pore_at(x, y, z), 1.0, "({x}, {y}, {z}) is under the head");
            }
            for y in band..=8 {
                assert_eq!(v.pore_at(x, y, z), 0.0, "({x}, {y}, {z}) is above the head");
            }
        }
    }
    assert!(v.total_residual().abs() < 1e-9, "residual {}", v.total_residual());
}

/// **A head rise across N rows moves exactly their pore room** out of the aquifer into
/// those cells, in the step that sees the crossing; the slab's top is far above the head,
/// so no seepage muddies the sum.
#[test]
fn a_head_rise_across_rows_moves_exactly_their_pore_room() {
    let (width, depth) = (4u32, 3u32);
    let mut w = slab(width, depth, 24, 14, 1e4, 0.3);
    water::water_table(&mut w, 1);
    let low = rows_under(&w, w.aquifer_head_m());
    // Raise the head by three rows' worth and let the table see it.
    let lift = w.config().aquifer_volume_for_head(0.3 + 3.0 * w.config().voxel_m)
        - w.config().aquifer_volume_for_head(0.3);
    w.apply(Command::ChargeAquifer { volume_m3: lift });
    let high = rows_under(&w, w.aquifer_head_m());
    assert_eq!(high, low + 3, "fixture: the head crossed three rows");
    let before = w.view().aquifer_m3;
    water::water_table(&mut w, 1);
    let paid = before - w.view().aquifer_m3;
    let cells = f64::from(width * depth * (high - low));
    let want = cells * unit(&w);
    assert!(
        (paid - want).abs() <= 1e-15 * before + 1e-15,
        "the rise moved {paid}, the {cells} cells' room is {want}"
    );
    for y in low..high {
        assert_eq!(w.view().pore_at(1, y, 1), 1.0, "row {y} joined the zone full");
    }
    // A second step with the head where it is moves nothing at all.
    let still = w.view().aquifer_m3;
    water::water_table(&mut w, 1);
    assert_eq!(w.view().aquifer_m3, still, "no crossing, no transfer");
}

/// **A head fall moves nothing at the crossing** — the rows it leaves keep their full pores
/// that step — and then those rows drain down to their field capacity into the aquifer under
/// them: the aquifer gets back exactly the water above field capacity of the cells the head
/// left, which is what the old per-step fill left them to as well.
#[test]
fn a_head_fall_leaves_the_rows_to_drain_back_to_the_aquifer() {
    let (width, depth) = (3u32, 2u32);
    let mut w = slab(width, depth, 24, 14, 1e4, 1.0);
    water::water_table(&mut w, 1);
    let high = rows_under(&w, w.aquifer_head_m());
    let drop = w.config().aquifer_volume_for_head(1.0)
        - w.config().aquifer_volume_for_head(1.0 - 2.0 * w.config().voxel_m);
    w.apply(Command::ChargeAquifer { volume_m3: -drop });
    let low = rows_under(&w, w.aquifer_head_m());
    assert_eq!(low + 2, high, "fixture: the head fell two rows");
    let before = w.view().aquifer_m3;
    water::water_table(&mut w, 1);
    assert_eq!(w.view().aquifer_m3, before, "the fall itself moves nothing");
    assert_eq!(w.view().pore_at(0, low, 0), 1.0, "the row it left is still full");
    for _ in 0..4000 {
        water::drain(&mut w, 1);
        water::water_table(&mut w, 1);
    }
    let fc = w.config().materials.field_capacity(Material::Soil);
    for y in low..high {
        let p = w.view().pore_at(0, y, 0);
        assert!((p - fc).abs() < 1e-9, "row {y} drained to {p}, not field capacity {fc}");
    }
    let back = w.view().aquifer_m3 - before;
    let want = f64::from(width * depth * (high - low)) * (1.0 - fc) * unit(&w);
    assert!(
        (back - want).abs() <= 1e-9 * want,
        "the aquifer got back {back}, the excess over field capacity is {want}"
    );
}

/// **A root drinking inside the saturated zone draws on the aquifer**: the cell stays full,
/// the aquifer gives exactly what the root received, and the books close.
#[test]
fn a_root_inside_the_zone_drinks_from_the_aquifer() {
    let mut w = slab(2, 2, 16, 8, 1e4, 0.6);
    water::water_table(&mut w, 1);
    let i = w.config().index(1, 2, 1);
    assert_eq!(w.view().pore_at(1, 2, 1), 1.0, "fixture: the cell is in the zone");
    let before = w.view().aquifer_m3;
    let mut gave = Vec::new();
    w.withdraw_pores(&[(i, 0.25 * unit(&w))], &mut gave);
    assert!((gave[0] - 0.25 * unit(&w)).abs() < 1e-15, "the root got {}", gave[0]);
    assert_eq!(w.view().pore_at(1, 2, 1), 1.0, "the cell is still full");
    assert!(
        (before - w.view().aquifer_m3 - gave[0]).abs() <= 1e-15 * before,
        "the aquifer paid what the root got"
    );
    assert!(w.view().total_residual().abs() < 1e-9, "residual {}", w.view().total_residual());
}

/// **The water books close over a long run** with rain, then a dry spell under evaporation,
/// with roots drinking from the top of every column the whole time and the head inside the
/// soil — every path the saturated zone takes part in: crossings both ways as drainage and
/// drinking move the aquifer, seepage at the head, and withdrawals inside the zone.
#[test]
fn the_books_close_through_rain_a_dry_spell_and_roots_drinking() {
    let (width, depth) = (8u32, 3u32);
    let mut w = World::empty(Config {
        width,
        height: 24,
        depth,
        voxel_m: 0.125,
        seed: 37,
        initial_aquifer_head_m: 0.9,
        evaporation_m_per_s: 2e-7,
        ..Config::default()
    });
    // A slope of soil: low on the west, high on the east, so the head cuts some columns'
    // soil and stands under others'.
    for x in 0..width as i64 {
        let top = 4 + 2 * x as u32;
        for z in 0..depth {
            for y in 1..=top {
                w.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let total0 = w.view().total_water_m3();
    let roots: Vec<usize> = (0..width as i64)
        .flat_map(|x| (0..depth).map(move |z| (x, z)))
        .flat_map(|(x, z)| {
            let top = 4 + 2 * x as u32;
            let w = &w;
            (top.saturating_sub(3)..=top).map(move |y| w.config().index(x, y, z))
        })
        .collect();
    let mut gave = Vec::new();
    let mut worst: f64 = 0.0;
    for tick in 0..12_000u32 {
        // Twenty minutes of showers every other minute, then a dry spell.
        if tick < 6_000 && (tick / 1_200) % 2 == 0 && tick % 20 == 0 {
            w.apply(Command::RainPulse { volume_m3: 2e-4 });
        }
        let ask = 2e-9;
        let batch: Vec<(usize, f64)> = roots.iter().map(|&i| (i, ask)).collect();
        w.withdraw_pores(&batch, &mut gave);
        w.step_with(1);
        worst = worst.max(w.view().total_residual().abs());
    }
    assert!(
        worst <= 1e-9 * total0.max(1.0),
        "the books opened by {worst} m³ over a run holding {total0} m³"
    );
    assert!(w.view().ledger.transpiration_out > 0.0, "the roots drank");
    assert!(w.view().ledger.rain_in > 0.0, "it rained");
    assert!(w.view().ledger.evaporation_out > 0.0, "it dried");
}
