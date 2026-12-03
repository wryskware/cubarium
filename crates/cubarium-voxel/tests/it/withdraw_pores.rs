//! `World::withdraw_pores`, the batched root-water withdrawal, against one
//! `Command::WithdrawPore` per cell on hand-built worlds: the same receipts, the same
//! water ledger, the same world (pore water, damp and drainable marks, atmosphere).
//!
//! The ledger and atmosphere agree to the bit here because these worlds start them at
//! zero: the batch books its summed receipts once (SEEP-LEDGER) while the commands add
//! each receipt to the running total, the same additions only from a zero start. On a
//! world with non-zero totals the two can differ by rounding.

use cubarium_voxel::{Command, Config, Material, World};

/// A soil slab with every cell at its own wetness, a rock cell and an air cell in it, under
/// the open or the closed budget.
fn slab(closed: bool) -> World {
    let config = Config {
        width: 8,
        height: 4,
        depth: 2,
        voxel_m: 0.5,
        closed_water_budget: closed,
        rain_m_per_s: 0.0,
        ..Config::default()
    };
    let mut w = World::empty(config.clone());
    let cap = config.materials.pore_capacity(Material::Soil) * config.voxel_volume();
    let mut k = 0u32;
    for z in 0..config.depth {
        for y in 0..3 {
            for x in 0..config.width as i64 {
                k += 1;
                let wet = (k * 37 % 101) as f64 / 100.0;
                if wet > 0.05 {
                    w.apply(Command::AddWater { x, y, z, volume_m3: wet * cap });
                }
                w.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w.apply(Command::SetMaterial { x: 3, y: 1, z: 0, material: Material::Rock });
    w
}

/// Ascending cells with asks below, at and above what each holds, a zero, a malformed
/// one, a rock cell and an air cell.
fn asks(w: &World) -> Vec<(usize, f64)> {
    let c = w.config();
    let cap = c.materials.pore_capacity(Material::Soil) * c.voxel_volume();
    let mut v: Vec<(usize, f64)> = Vec::new();
    let mut k = 0u32;
    for z in 0..c.depth {
        for y in 0..4 {
            for x in 0..c.width as i64 {
                k += 1;
                let ask = match k % 6 {
                    0 => 0.0,
                    1 => 2.0 * cap,
                    2 => f64::NAN,
                    3 => -0.1,
                    _ => (k % 7) as f64 / 13.0 * cap,
                };
                v.push((c.index(x, y, z), ask));
            }
        }
    }
    v
}

fn per_cell(w: &mut World, cells: &[(usize, f64)]) -> Vec<f64> {
    cells
        .iter()
        .map(|&(i, volume_m3)| {
            let (x, y, z) = w.config().coords(i);
            -w.apply(Command::WithdrawPore { x: x as i64, y, z, volume_m3 })
        })
        .collect()
}

#[test]
fn the_batch_gives_what_the_per_cell_commands_give_and_leaves_the_same_world() {
    for closed in [false, true] {
        let mut a = slab(closed);
        let mut b = a.clone();
        let cells = asks(&a);
        let one_by_one = per_cell(&mut a, &cells);
        let mut batched = Vec::new();
        b.withdraw_pores(&cells, &mut batched);

        assert_eq!(batched.len(), cells.len());
        for (k, (&p, &q)) in one_by_one.iter().zip(&batched).enumerate() {
            assert!(p == q, "cell {:?}: per cell {p}, batched {q}", cells[k]);
        }
        assert!(batched.iter().any(|&g| g > 0.0), "nothing was withdrawn");
        assert!(batched.iter().any(|&g| g == 0.0), "no ask was refused or empty");
        assert_eq!(a.view().ledger, b.view().ledger, "the water ledger");
        assert_eq!(a.view().atmosphere_m3.to_bits(), b.view().atmosphere_m3.to_bits());
        assert_eq!(a.view().soil(), b.view().soil(), "the pore water the pack diffs");
        // Every field, the damp and drainable sets included.
        assert!(a == b, "the worlds differ after the same withdrawals (closed {closed})");
        // And the world steps on identically from there.
        a.step();
        b.step();
        assert!(a == b, "the worlds differ one tick later (closed {closed})");
        let r = b.view().water_residual();
        assert!(r.abs() < 1e-12, "water residual {r}");
    }
}

// ------------------------------------------- PAR-START: the batch split by soil column

/// A soil slab `top` rows deep over many columns, each cell at its own wetness, under a
/// water table at `head_m` holding an aquifer of `porosity`: rows under the head saturated
/// (the aquifer's), the rest in their layers' buckets. One step fits the change journals.
fn table_slab(porosity: f64, head_m: f64, closed: bool) -> World {
    let (width, depth, top) = (12u32, 7u32, 8u32);
    let config = Config {
        width,
        height: 14,
        depth,
        voxel_m: 0.125,
        seed: 5,
        rain_m_per_s: 0.0,
        closed_water_budget: closed,
        aquifer_porosity: porosity,
        initial_aquifer_head_m: head_m,
        ..Config::default()
    };
    let mut w = World::empty(config.clone());
    let cap = config.materials.pore_capacity(Material::Soil) * config.voxel_volume();
    let mut k = 0u32;
    for z in 0..depth {
        for x in 0..width as i64 {
            for y in 1..=top {
                k += 1;
                let wet = (k * 37 % 101) as f64 / 100.0;
                if wet > 0.05 {
                    w.apply(Command::AddWater { x, y, z, volume_m3: wet * cap });
                }
                w.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w.apply(Command::SetMaterial { x: 3, y: 2, z: 1, material: Material::Rock });
    cubarium_voxel::water::water_table(&mut w, 1);
    w.step();
    w
}

/// Every soil cell of every column asked once, rows inside and above the saturated zone,
/// with asks below, at and above what a cell holds; a cell asked twice (two draws on one
/// bucket, in order), malformed asks, an index past the world, rock and air; and the batch
/// not in voxel order, so a column's entries come in the batch's order, not a sorted one.
fn table_asks(w: &World, scale: f64) -> Vec<(usize, f64)> {
    let c = w.config();
    let cap = c.materials.pore_capacity(Material::Soil) * c.voxel_volume();
    let mut v: Vec<(usize, f64)> = Vec::new();
    let mut k = 0u32;
    for y in 0..10 {
        for z in 0..c.depth {
            for x in 0..c.width as i64 {
                k += 1;
                let ask = match k % 9 {
                    0 => 0.0,
                    1 => 3.0 * cap,
                    2 if k % 4 == 0 => f64::NAN,
                    3 if k % 5 == 0 => -0.1,
                    _ => (k % 7) as f64 / 13.0 * cap,
                };
                v.push((c.index(x, y, z), ask * scale));
            }
        }
    }
    v.push((c.cells(), 0.1 * cap));
    v.push((c.index(5, 7, 3), 0.4 * cap * scale));
    v.push((c.index(5, 7, 3), 0.4 * cap * scale));
    let third = v.len() / 3;
    v.rotate_left(third);
    v
}

/// **The batch split by soil column is the serial batch to the bit**, at 1, 2 and many
/// workers with the fan-out forced from one entry: the receipts, the world (pore water,
/// aquifer, ledger, atmosphere, damp and drainable marks), the pore water's change journal,
/// and the world a step later. Over a world with no saturated zone, one whose aquifer the
/// batch cannot run short (the split path), and one it can (where the split must step aside:
/// a short draw lowers the zone for every later entry).
#[test]
fn the_batch_split_by_column_is_the_serial_batch_at_any_thread_count() {
    let cases = [
        ("no zone", 1e4, 0.0, 1.0, 1.0),
        ("deep aquifer", 1e4, 0.5, 1.0, 1.0),
        ("short aquifer", 0.3, 0.5, 40.0, 0.0),
        ("short aquifer", 0.6, 0.5, 40.0, 0.0),
        ("short aquifer", 1.0, 0.5, 40.0, 0.0),
        ("short aquifer", 2.0, 0.5, 40.0, 0.0),
    ];
    let mut fell = 0;
    for (label, porosity, head, scale, closed) in cases {
        let fresh = || table_slab(porosity, head, closed > 0.5);
        let probe = fresh();
        let sat = probe.view().soil().map_or(0, |s| s.sat_rows());
        assert_eq!(sat > 0, head > 0.0, "{label}: fixture: the saturated zone");
        let cells = table_asks(&probe, scale);
        let mut serial = fresh();
        let key = serial.view().soil().unwrap().journal().key();
        let mut want = Vec::new();
        serial.withdraw_pores(&cells, &mut want);
        let want_changes = serial.view().soil().unwrap().journal().changes_since(key).expect("fixture: the journal is fitted");
        assert!(want.iter().any(|&g| g > 0.0), "{label}: fixture: nothing was withdrawn");
        assert!(!want_changes.is_empty(), "{label}: fixture: no bucket was marked");
        let marked = |c: &cubarium_voxel::water_journal::TileChanges| (c.is_all(), c.len(), c.iter().collect::<Vec<_>>());
        if label == "short aquifer" && serial.view().soil().unwrap().sat_rows() < sat {
            fell += 1;
        }
        let mut serial_on = serial.clone();
        serial_on.step();
        for threads in [1, 2, 8, 24] {
            let mut split = fresh();
            let key = split.view().soil().unwrap().journal().key();
            let mut got = Vec::new();
            split.withdraw_pores_below(&cells, &mut got, threads, 1);
            assert_eq!(got.len(), want.len());
            for (k, (&a, &b)) in want.iter().zip(&got).enumerate() {
                assert!(a.to_bits() == b.to_bits(), "{label}, {threads} threads: entry {k} {:?}: serial {a}, split {b}", cells[k]);
            }
            assert_eq!(serial.view().ledger, split.view().ledger, "{label}, {threads} threads: the ledger");
            assert_eq!(serial.view().aquifer_m3.to_bits(), split.view().aquifer_m3.to_bits(), "{label}, {threads} threads: the aquifer");
            assert_eq!(serial.view().atmosphere_m3.to_bits(), split.view().atmosphere_m3.to_bits(), "{label}, {threads} threads");
            assert!(serial == split, "{label}, {threads} threads: the worlds differ");
            let changes = split.view().soil().unwrap().journal().changes_since(key).unwrap();
            assert_eq!(
                marked(&changes),
                marked(&want_changes),
                "{label}, {threads} threads: the pore water's change marks"
            );
            split.step();
            assert!(serial_on == split, "{label}, {threads} threads: the worlds differ a step later");
        }
    }
    assert!(fell > 0, "fixture: no batch ran its aquifer short");
}
