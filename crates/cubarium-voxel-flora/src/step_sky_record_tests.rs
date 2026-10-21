//! TERRAIN-EDITS (independent tests): the plants' sky cache across terrain orders. A child
//! of `step`, so a case drives `refresh_sky_cache` directly. When the terrain moves, the
//! cache may drop any entry but must not keep one whose value moved: every entry it keeps
//! equals what a fresh world (a decoded save, its sky memo empty) computes for that face.

use super::*;
use crate::{Flora, FloraConfig, Site};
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

/// 64 columns (a seam at 0 / 63, a record chunk border at 31 / 32) × 20 × 10 rows: soil
/// hills over `x < 40`, an open pit (bedrock only, nine open rows) over `x ≥ 40`.
fn hills() -> World {
    let mut w = World::empty(VoxelConfig {
        width: 64,
        depth: 20,
        height: 10,
        voxel_m: 1.0,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        ..VoxelConfig::default()
    });
    let mut order = Vec::new();
    for z in 0..20u32 {
        for x in 0..40i64 {
            for y in 1..=1 + ((x as u32 * 7 + z * 3) % 4) {
                order.push(ce(x, y, z, Material::Soil));
            }
        }
    }
    w.apply_batch(&order);
    w
}

/// Every support face of `w`, ascending.
fn sites(w: &World) -> Vec<Site> {
    let (v, c) = (w.view(), w.config());
    let mut out = Vec::new();
    for x in 0..c.width {
        for y in 0..c.height {
            for z in 0..c.depth {
                if v.is_support(i64::from(x), y, z) {
                    out.push(Site { x, y, z });
                }
            }
        }
    }
    out
}

/// The cache filled at every support face, then after each order brought along by
/// `refresh_sky_cache`: every kept entry is the fresh world's value. A floating block high
/// over the pit changes faces on the pit floor 12+ columns away, through the 30° rays; a
/// dig in the hills changes faces beside and below it; a swap changes nothing it reads;
/// orders cross the seam and the chunk border. Small orders must keep most of the cache
/// (else this tests only the drop-everything path). Catches a cone too narrow or not wrapped
/// at the seam, a ray test that misses a sampled cell, and a cache kept whole across a move.
#[test]
fn the_plants_sky_cache_keeps_only_unchanged_faces() {
    let mut world = hills();
    let mut flora = Flora::new(FloraConfig::default());
    refresh_sky_cache(&mut flora, &world);
    let fill = |flora: &mut Flora, world: &World| {
        let view = world.view();
        for s in sites(world) {
            sky_at(&mut flora.sky, &view, s);
        }
    };
    fill(&mut flora, &world);
    let mut orders: Vec<Vec<CellEdit>> = vec![
        vec![ce(52, 8, 10, Material::Rock)],
        vec![ce(52, 8, 10, Material::Air)],
        vec![ce(31, 4, 9, Material::Air), ce(32, 4, 9, Material::Air), ce(32, 3, 9, Material::Air)],
        vec![ce(63, 6, 3, Material::Rock), ce(0, 6, 3, Material::Rock)],
        vec![ce(5, 1, 3, Material::Rock)],
    ];
    let mut rng = Rng(0xF10A_5C1E);
    let xs = [0i64, 63, -1, 31, 32, 50, 64];
    for _ in 0..6 {
        let mut order = Vec::new();
        for _ in 0..1 + rng.below(4) {
            let x = if rng.below(2) == 0 { xs[rng.below(xs.len() as u64) as usize] } else { rng.below(64) as i64 };
            let m = [Material::Air, Material::Soil, Material::Rock][rng.below(3) as usize];
            order.push(ce(x, 1 + rng.below(9) as u32, rng.below(20) as u32, m));
        }
        orders.push(order);
    }
    let (mut kept_most, mut far_changed) = (0, false);
    for (k, order) in orders.iter().enumerate() {
        let before: Vec<(Site, f64)> = flora.sky.clone();
        world.apply_batch(order);
        refresh_sky_cache(&mut flora, &world);
        let fresh = World::load(&world.save()).expect("round trip");
        let fv = fresh.view();
        for &(s, v) in &flora.sky {
            let truth = fv.sky_visibility(i64::from(s.x), s.y, s.z);
            assert_eq!(v, truth, "order {k}: kept {s:?} reads {v}, fresh {truth}");
        }
        kept_most += usize::from(flora.sky.len() * 2 > before.len());
        if k == 0 {
            far_changed = before
                .iter()
                .any(|&(s, v)| s.y == 0 && s.x == 40 && fv.sky_visibility(40, 0, s.z) != v);
        }
        fill(&mut flora, &world);
    }
    assert!(far_changed, "fixture: the block changed a pit-floor face 12 columns off");
    assert!(kept_most >= 5, "fixture: small orders kept most of the cache ({kept_most})");
}
