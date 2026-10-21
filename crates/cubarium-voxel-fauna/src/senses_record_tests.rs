//! TERRAIN-EDITS (independent tests): the litter scent's support-face graph patched from
//! the terrain change record equals a whole build, node for node — when it patches at all.
//! A child of `senses`, so a case compares `Connectivity` directly.

use super::*;
use cubarium_voxel::{CellEdit, Config as VoxelConfig, Material, World};

fn ce(x: i64, y: u32, z: u32, material: Material) -> CellEdit {
    CellEdit { x, y, z, material }
}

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

fn same(a: &Connectivity, b: &Connectivity, at: &str) {
    assert_eq!(a.version, b.version, "{at}: version");
    assert_eq!((a.width, a.height, a.depth), (b.width, b.height, b.depth), "{at}: shape");
    assert_eq!(a.col_start, b.col_start, "{at}: column starts");
    assert_eq!(a.y, b.y, "{at}: node rows");
    assert_eq!(a.cell, b.cell, "{at}: node cells");
    assert_eq!(a.neighbors, b.neighbors, "{at}: neighbours");
}

/// The top solid row of column `(x, z)` by reading `material` (bedrock at row 0 at least).
fn top(w: &World, x: i64, z: u32) -> u32 {
    let v = w.view();
    (0..w.config().height).rev().find(|&y| v.material_at(x, y, z).is_solid()).unwrap_or(0)
}

/// 36 columns (a seam at 0 / 35; the record's chunk border at 31 / 32) × 8 × 7 rows of soil
/// hills, one support face per column.
fn hills() -> World {
    let mut w = World::empty(VoxelConfig {
        width: 36,
        depth: 8,
        height: 7,
        voxel_m: 1.0,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        ..VoxelConfig::default()
    });
    let mut order = Vec::new();
    for z in 0..8u32 {
        for x in 0..36i64 {
            for y in 1..=1 + ((x as u32 * 5 + z) % 4) {
                order.push(ce(x, y, z, Material::Soil));
            }
        }
    }
    w.apply_batch(&order);
    w
}

/// Orders that move column tops (a top dug, a cell laid on top, on the seam and the chunk
/// border, a column dug and refilled in one order, a soil ↔ rock swap) keep every column's
/// face count, so the graph patches — and the patch is the whole build, neighbours across
/// the seam included. An order that opens a ledge under a top (two faces where there was
/// one) may refuse to patch, but a patch it gives is still the whole build. Catches a
/// touched column's faces not re-read, a neighbour column's links left pointing at a face
/// that moved (the seam's wrap especially), and a patch accepted after a face count changed.
#[test]
fn the_litter_graph_patched_from_the_record_is_the_whole_build() {
    let mut w = hills();
    let mut g = Connectivity::build(&w.view());
    let mut rng = Rng(0x11D7_0003);
    let mut patched = 0;
    for k in 0..14 {
        let mut order = Vec::new();
        let xs = [0i64, 35, 31, 32, -1];
        for _ in 0..1 + rng.below(4) {
            let x = if rng.below(2) == 0 { xs[rng.below(5) as usize] } else { rng.below(36) as i64 };
            let z = rng.below(8) as u32;
            if order.iter().any(|e: &CellEdit| e.x.rem_euclid(36) == x.rem_euclid(36) && e.z == z) {
                continue;
            }
            let t = top(&w, x, z);
            match rng.below(4) {
                0 if t >= 1 => order.push(ce(x, t, z, Material::Air)),
                1 if t + 2 < 7 => order.push(ce(x, t + 1, z, Material::Soil)),
                2 if t >= 1 => order.push(ce(x, t, z, if rng.below(2) == 0 { Material::Rock } else { Material::Soil })),
                _ if t >= 1 => {
                    // Dug and refilled as another spelling of the same column.
                    order.push(ce(x, t, z, Material::Air));
                    order.push(ce(x + 36, t, z, Material::Rock));
                }
                _ => {}
            }
        }
        w.apply_batch(&order);
        let view = w.view();
        let whole = Connectivity::build(&view);
        let p = g.patched(&view).unwrap_or_else(|| panic!("order {k}: face counts held, the graph patches"));
        same(&p, &whole, &format!("order {k}"));
        patched += 1;
        g = p;
    }
    assert_eq!(patched, 14);

    // A ledge: column (10, 3) dug under its top — two support faces where there was one.
    let t = top(&w, 10, 3);
    assert!(t >= 2, "fixture: column (10, 3) is at least two cells deep ({t})");
    w.apply_batch(&[ce(10, t - 1, 3, Material::Air)]);
    let view = w.view();
    let whole = Connectivity::build(&view);
    if let Some(p) = g.patched(&view) {
        same(&p, &whole, "a ledge");
    }
}

/// The graph built on one world is never patched from another's record, even at the next
/// version of the same terrain: a clone or a decoded world has its own identity. Catches a
/// patch keyed on the version alone, which would take a clone's later edits as if they
/// followed this world's history.
#[test]
fn the_litter_graph_does_not_patch_across_worlds() {
    let w = hills();
    let g = Connectivity::build(&w.view());
    for (what, mut other) in [("a clone", w.clone()), ("a decoded world", World::load(&w.save()).expect("round trip"))] {
        let t = top(&other, 4, 4);
        other.apply_batch(&[ce(4, t, 4, Material::Air)]);
        assert!(g.patched(&other.view()).is_none(), "{what}: not this world's record");
    }
}
