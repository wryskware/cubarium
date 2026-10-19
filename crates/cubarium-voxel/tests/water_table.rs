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

/// **A head fall moves nothing at the crossing** — the rows it leaves join the soil buckets
/// above them full, and no water enters or leaves the aquifer that step — and then drainage
/// takes everything above field capacity down into the aquifer under them: the aquifer gets
/// back exactly the water the soil held over its field capacity once the rows had left the
/// zone, and no row is left over field capacity.
#[test]
fn a_head_fall_leaves_the_rows_to_drain_back_to_the_aquifer() {
    let (width, depth) = (3u32, 2u32);
    let top = 14u32;
    let mut w = slab(width, depth, 24, top, 1e4, 1.0);
    water::water_table(&mut w, 1);
    let high = rows_under(&w, w.aquifer_head_m());
    let drop = w.config().aquifer_volume_for_head(1.0)
        - w.config().aquifer_volume_for_head(1.0 - 2.0 * w.config().voxel_m);
    w.apply(Command::ChargeAquifer { volume_m3: -drop });
    let low = rows_under(&w, w.aquifer_head_m());
    assert_eq!(low + 2, high, "fixture: the head fell two rows");
    let (before, stored) = (w.view().aquifer_m3, w.view().stored_m3());
    water::water_table(&mut w, 1);
    assert_eq!(w.view().aquifer_m3, before, "the fall itself moves no aquifer water");
    assert!((w.view().stored_m3() - stored).abs() <= 1e-15 * stored, "nor any water at all");
    // What the soil holds over field capacity now that the rows are out of the zone.
    let fc = w.config().materials.field_capacity(Material::Soil);
    let over: f64 = (0..width as i64)
        .flat_map(|x| (0..depth).map(move |z| (x, z)))
        .flat_map(|(x, z)| (low..=top).map(move |y| (x, y, z)))
        .map(|(x, y, z)| (w.view().pore_at(x, y, z) - fc).max(0.0) * unit(&w))
        .sum();
    assert!(over > 0.0, "fixture: the rows that left hold water over field capacity");
    for _ in 0..4000 {
        water::drain(&mut w, 1);
        water::water_table(&mut w, 1);
    }
    for y in low..=top {
        let p = w.view().pore_at(0, y, 0);
        assert!(p <= fc + 1e-9, "row {y} still holds {p}, over field capacity {fc}");
    }
    let back = w.view().aquifer_m3 - before;
    assert!(
        (back - over).abs() <= 1e-9 * over,
        "the aquifer got back {back}, the water over field capacity was {over}"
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

// ------------------------------------------------------------- WATER-TABLE (b): the buckets

/// One column of soil rows `1..=top` over bedrock, every row holding `fill` of its pore
/// space, the head at zero (no saturated zone).
fn wet_column(top: u32, fill: f64) -> World {
    let mut w = slab(1, 1, 32, top, 0.35, 0.0);
    let u = unit(&w);
    for y in 1..=top {
        // Free water into the air above the run, then infiltrated: the commands only.
        w.apply(Command::AddWater { x: 0, y: top + 1, z: 0, volume_m3: fill * u });
        for _ in 0..400 {
            water::infiltrate(&mut w, cubarium_voxel::DT / 4.0, 1);
            water::drain(&mut w, 1);
            if w.view().free_at(0, top + 1, 0) == 0.0 {
                break;
            }
        }
        let _ = y;
    }
    w
}

/// **A root's withdrawal debits the soil buckets by exactly what the root received**, in a
/// single-row top layer and in a deep layer many rows thick, and touches nothing else: the
/// aquifer and the free water stand still and the books close.
#[test]
fn a_root_withdrawal_debits_the_buckets_by_exactly_what_it_received() {
    let mut w = wet_column(20, 0.5);
    let (free, aquifer) = (w.pooled_m3(), w.view().aquifer_m3);
    let top = w.config().index(0, 20, 0);
    let deep = w.config().index(0, 6, 0);
    assert!(w.view().pore(top) > 0.0 && w.view().pore(deep) > 0.0, "fixture: both rows hold water");
    let before = w.pore_m3();
    let mut gave = Vec::new();
    w.withdraw_pores(&[(top, 1e-6), (deep, 3e-6)], &mut gave);
    let received: f64 = gave.iter().sum();
    assert!((gave[0] - 1e-6).abs() < 1e-18 && (gave[1] - 3e-6).abs() < 1e-18, "{gave:?}");
    assert!(
        (before - w.pore_m3() - received).abs() <= 1e-15 * before,
        "the buckets lost {}, the roots received {received}",
        before - w.pore_m3()
    );
    assert_eq!((w.pooled_m3(), w.view().aquifer_m3), (free, aquifer), "nothing else moved");
    assert!((w.view().ledger.transpiration_out - received).abs() < 1e-18);
    assert!(w.view().total_residual().abs() < 1e-12, "residual {}", w.view().total_residual());
    // A withdrawal asking for more than a bucket holds gets the bucket's water, no more.
    let all = w.pore_m3();
    w.withdraw_pores(&[(top, 1.0)], &mut gave);
    assert!(gave[0] > 0.0 && gave[0] < all, "capped by its bucket: {}", gave[0]);
    assert_eq!(w.view().pore(top), 0.0, "the top bucket gave everything");
}

/// **Infiltration into a bucket never exceeds its capacity**: a deep pond over a soil run
/// soaks in for a long while, and no row ever reads over full, the pond loses exactly what the
/// soil gains, and the run's water never passes the pore space it has.
#[test]
fn infiltration_never_fills_a_bucket_past_its_capacity() {
    let mut w = slab(1, 1, 32, 10, 0.35, 0.0);
    let u = unit(&w);
    w.apply(Command::AddWater { x: 0, y: 11, z: 0, volume_m3: w.config().voxel_volume() });
    w.apply(Command::AddWater { x: 0, y: 12, z: 0, volume_m3: w.config().voxel_volume() });
    let total = w.pooled_m3() + w.pore_m3();
    for _ in 0..4000 {
        for _ in 0..4 {
            water::infiltrate(&mut w, cubarium_voxel::DT / 4.0, 1);
            water::fall(&mut w, 1);
        }
        water::drain(&mut w, 1);
        for y in 1..=10 {
            let p = w.view().pore_at(0, y, 0);
            assert!(p <= 1.0, "row {y} reads {p}");
        }
        assert!(w.pore_m3() <= 10.0 * u * (1.0 + 1e-12), "the run holds {} of {}", w.pore_m3(), 10.0 * u);
    }
    // Soil on bedrock drains to the aquifer, so count it too.
    let now = w.pooled_m3() + w.pore_m3() + w.view().aquifer_m3;
    assert!((now - total).abs() <= 1e-12 * total, "{now} against {total}");
    assert!(w.pore_m3() > 0.0 && w.pooled_m3() < 2.0 * w.config().voxel_volume(), "the pond soaked in");
}

/// **A drip into a roofed void conserves**: soil over field capacity roofing an air pocket
/// drips into it, and the pocket gains exactly what the soil lost.
#[test]
fn a_drip_into_a_roofed_void_conserves() {
    let mut w = slab(1, 1, 32, 12, 0.35, 0.0);
    // Carve a pocket at rows 3..=4 under rows 5..=12 of soil.
    for y in 3..=4 {
        w.apply(Command::SetMaterial { x: 0, y, z: 0, material: Material::Air });
    }
    // Wet the roofing soil from above until water reaches the pocket.
    let pocket = |w: &World| (3..=4).map(|y| w.view().free_at(0, y, 0)).sum::<f64>() * w.config().voxel_volume();
    for _ in 0..200 {
        w.apply(Command::AddWater { x: 0, y: 13, z: 0, volume_m3: w.config().voxel_volume() });
        for _ in 0..100 {
            w.step_with(1);
        }
        if pocket(&w) > 0.0 {
            break;
        }
    }
    assert!(pocket(&w) > 0.0, "fixture: the soil over the pocket never wetted through");
    let soil_before = w.pore_m3();
    let (pocket_before, above_before) = (pocket(&w), w.view().free_at(0, 13, 0));
    let aquifer_before = w.view().aquifer_m3;
    for _ in 0..2000 {
        water::drain(&mut w, 1);
    }
    let dripped = pocket(&w) - pocket_before;
    assert!(dripped > 0.0, "nothing dripped");
    let lost = soil_before - w.pore_m3();
    let to_aquifer = w.view().aquifer_m3 - aquifer_before;
    assert_eq!(w.view().free_at(0, 13, 0), above_before, "drainage moves no free water above");
    assert!(
        (lost - dripped - to_aquifer).abs() <= 1e-15 * soil_before.max(1e-9),
        "the soil lost {lost}, the pocket gained {dripped}, the aquifer {to_aquifer}"
    );
    assert!(w.view().total_residual().abs() < 1e-12, "residual {}", w.view().total_residual());
}
