//! TERRAIN-EDITS (independent tests): the seep sites brought along from the change record
//! equal a whole read of the terrain. A site is a void cell at row 1 or above whose cell
//! below is porous and permeable, so an edit decides its own cell and the one over it — and
//! a swap that keeps solidity (soil ↔ bedrock) still moves a site.

use super::*;
use crate::{CellEdit, Config, Material, World};

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        let mut x = self.0.max(1);
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x % n
    }
}

fn ce(x: i64, y: u32, z: u32, material: Material) -> CellEdit {
    CellEdit { x, y, z, material }
}

/// After every order the cached sites, brought along from the version before, equal the
/// sites of a fresh read, in index order, at the new version. Orders swap the soil under air
/// for bedrock and back (no flip, a site lost and regained), dig and fill at row 1 and at the
/// top row (whose cell over it is off the world), cross the seam and chunk border, and write
/// cells twice. Catches the cell over an edit not re-read, a swap ignored because it keeps
/// solidity, a merge that drops or duplicates an untouched site, and the version not moved.
#[test]
fn seep_sites_brought_along_equal_a_fresh_read() {
    let (wd, dp, ht) = (40u32, 6u32, 6u32);
    let mut w = World::empty(Config {
        width: wd,
        depth: dp,
        height: ht,
        voxel_m: 1.0,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        ..Config::default()
    });
    let mut ground = Vec::new();
    for z in 0..dp {
        for x in 0..i64::from(wd) {
            for y in 1..=1 + (x as u32 + z) % 3 {
                ground.push(ce(x, y, z, if x % 7 == 0 { Material::Rock } else { Material::Soil }));
            }
        }
    }
    w.apply_batch(&ground);
    let mut sites = SeepSites::default().ensure(&w);
    let mats = [Material::Air, Material::Soil, Material::Rock, Material::Bedrock];
    let xs = [0i64, 39, -1, 31, 32];
    let mut rng = Rng(0x05EE_9001);
    let mut orders: Vec<Vec<CellEdit>> = vec![
        // Column (5, 2) is soil on rows 1–2: the soil under its first air cell (row 3)
        // swapped for bedrock, so that site goes; then back.
        vec![ce(5, 2, 2, Material::Bedrock)],
        vec![ce(5, 2, 2, Material::Soil)],
        // Top row: a solid there, then dug again.
        vec![ce(3, ht - 1, 0, Material::Soil), ce(3, ht - 2, 0, Material::Soil)],
        vec![ce(3, ht - 1, 0, Material::Air)],
        // Row 1 dug to the bedrock: its own site goes (bedrock below), the one over it comes
        // only if it has soil under it.
        vec![ce(31, 1, 4, Material::Air), ce(32, 1, 4, Material::Air)],
    ];
    for _ in 0..12 {
        let mut order = Vec::new();
        for _ in 0..1 + rng.below(5) {
            let x = if rng.below(2) == 0 { xs[rng.below(5) as usize] } else { rng.below(u64::from(wd)) as i64 };
            let (y, z) = (1 + rng.below(u64::from(ht) - 1) as u32, rng.below(u64::from(dp)) as u32);
            order.push(ce(x, y, z, mats[rng.below(4) as usize]));
            if rng.below(3) == 0 {
                order.push(ce(x + i64::from(wd), y, z, mats[rng.below(4) as usize]));
            }
        }
        orders.push(order);
    }
    let mut moved = 0;
    for (k, order) in orders.iter().enumerate() {
        let before = sites.cells.clone();
        w.apply_batch(order);
        sites = sites.ensure(&w);
        let fresh = SeepSites::default().ensure(&w);
        assert_eq!(sites.cells, fresh.cells, "order {k}: sites");
        assert_eq!(sites.version, Some(w.terrain_version), "order {k}: version");
        moved += usize::from(before != sites.cells);
        if k == 0 {
            let lost = w.config.index(5, 3, 2) as u32;
            assert!(before.contains(&lost) && !sites.cells.contains(&lost), "fixture: the swap removed a site");
        }
    }
    assert!(moved >= 6, "fixture: orders moved the sites ({moved})");
}
