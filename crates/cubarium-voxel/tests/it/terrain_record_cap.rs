//! DIG-512-TESTS: one dig order at the terrain record's cap.
//!
//! Contract: the ring keeps the last `TERRAIN_LOG_CAP` edits; a reader is either told every edit
//! since its version or told `None` (rebuild globally), never a partial list. The existing ring
//! test (`terrain_record.rs`) walks the cap with single-cell batches and with one order far past
//! it; this one puts the edge inside **one** order, the case DIG-512 raised the cap for (a pit
//! committed as a single batch): exactly the cap's cells in one order are all listed, one cell
//! more and the version before it is refused while later orders are listed again. The cap is
//! read symbolically, never pinned.
#![forbid(unsafe_code)]

use cubarium_voxel::edit_log::TERRAIN_LOG_CAP;
use cubarium_voxel::{CellEdit, Config, Material, World};

/// A dry world tall enough for `cells` cells of rows `width × depth`, plus a spare row.
fn dry(width: u32, depth: u32, cells: usize) -> World {
    let height = (cells as u32).div_ceil(width * depth) + 2;
    World::empty(Config {
        width,
        depth,
        height,
        voxel_m: 1.0,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        ..Config::default()
    })
}

/// The first `n` cells in row order, as rock.
fn order(w: &World, n: usize) -> Vec<CellEdit> {
    let c = w.config();
    (0..n)
        .map(|i| {
            let (x, y, z) = c.coords(i);
            CellEdit { x: i64::from(x), y, z, material: Material::Rock }
        })
        .collect()
}

/// **One order of exactly the cap's cells is listed whole; one cell more is refused to the
/// readers before it, and the next order is listed.** Rejects the ring dropping an order's own
/// first edit at the cap (an off-by-one: the reader would rebuild globally for an order the ring
/// can hold) and a list handed out with the order's first edits missing (a partial patch).
#[test]
fn one_order_of_the_caps_cells_is_listed_whole_and_one_cell_more_is_refused() {
    let (wd, dp) = (64u32, 16u32);
    for (n, listed) in [(TERRAIN_LOG_CAP, true), (TERRAIN_LOG_CAP + 1, false)] {
        let mut w = dry(wd, dp, n);
        // An earlier order, so the ring is not empty when the big one arrives.
        let top = w.config().height - 1;
        w.apply_batch(&[CellEdit { x: 3, y: top, z: 3, material: Material::Soil }]);
        let before = w.terrain_version();
        let big = order(&w, n);
        let got = w.apply_batch(&big);
        assert_eq!(got.changed, n, "fixture: every cell of the order changed");
        assert_eq!(w.terrain_version(), before + 1, "one order, one version");
        let since = w.terrain_changes_since(before).map(|e| e.map(|e| e.cell).collect::<Vec<_>>());
        if listed {
            let mut cells = since.unwrap_or_else(|| panic!("an order of {n} cells (the cap) was refused"));
            cells.sort_unstable();
            let want: Vec<u32> = (0..n as u32).collect();
            assert!(cells == want, "an order of the cap's cells is listed with every cell once ({} listed)", cells.len());
        } else {
            assert!(since.is_none(), "an order one cell past the cap was listed ({:?} cells): a partial patch", since.map(|c| c.len()));
        }
        // The next order is listed whatever came before.
        let now = w.terrain_version();
        w.apply_batch(&[CellEdit { x: 5, y: top, z: 1, material: Material::Rock }]);
        let next: Option<Vec<u32>> = w.terrain_changes_since(now).map(|e| e.map(|e| e.cell).collect());
        let c = w.config();
        assert_eq!(next, Some(vec![(top * c.depth + 1) * c.width + 5]), "n = {n}: the order after is listed");
    }
}
