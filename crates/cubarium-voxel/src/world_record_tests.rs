//! TERRAIN-EDITS (independent tests): the world's own terrain caches brought along from the
//! change record — the sky memo by the edits' sky cone, the void runs by the touched
//! columns — equal a fresh world's after random orders. The fresh world is a decoded save:
//! its memo is empty and its void runs dirty, so it computes everything from `material`.

use super::*;

const MATS: [Material; 4] = [Material::Air, Material::Soil, Material::Rock, Material::Bedrock];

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

/// 64 columns (two record chunks, a seam at 0 / 63) × 20 × 10 rows: hills of soil and rock
/// on bedrock over `x < 40`, a cave under them, and an open pit (bedrock only) over
/// `x ≥ 40`, nine open rows tall.
fn hills() -> World {
    let (wd, dp, ht) = (64u32, 20u32, 10u32);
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
    let mut order = Vec::new();
    for z in 0..dp {
        for x in 0..40i64 {
            let top = 1 + ((x as u32 * 7 + z * 3) % 4);
            for y in 1..=top {
                order.push(ce(x, y, z, if (x + i64::from(y)) % 5 == 0 { Material::Rock } else { Material::Soil }));
            }
        }
    }
    w.apply_batch(&order);
    // A cave: its cells void below solid.
    w.apply_batch(&[ce(10, 2, 5, Material::Air), ce(11, 2, 5, Material::Air)]);
    w
}

/// Every face's sky visibility read through `w`'s memo, filling it.
fn fill_memo(w: &World) -> Vec<f64> {
    let c = &w.config;
    let v = w.view();
    let mut out = Vec::with_capacity(c.cells());
    for y in 0..c.height - 1 {
        for z in 0..c.depth {
            for x in 0..i64::from(c.width) {
                out.push(v.sky_visibility(x, y, z));
            }
        }
    }
    out
}

fn random_order(rng: &mut Rng, c: &Config) -> Vec<CellEdit> {
    // Columns on the seam, the chunk border, the pit and anywhere.
    let xs = [0i64, 63, -1, 31, 32, 45, 50, 64];
    let mut order = Vec::new();
    for _ in 0..1 + rng.below(6) {
        let x = if rng.below(2) == 0 {
            xs[rng.below(xs.len() as u64) as usize]
        } else {
            rng.below(u64::from(c.width)) as i64
        };
        let (y, z) = (1 + rng.below(u64::from(c.height) - 1) as u32, rng.below(u64::from(c.depth)) as u32);
        order.push(ce(x, y, z, MATS[rng.below(4) as usize]));
        if rng.below(3) == 0 {
            // The same cell again, another way round the ring.
            order.push(ce(x - i64::from(c.width), y, z, MATS[rng.below(4) as usize]));
        }
    }
    order
}

/// The orders for the memo and void-run checks: a floating block high over the open pit
/// (whose 30° rays reach faces on the pit floor 12–14 columns away), its removal, a dig into
/// the hills across the chunk border, a cave cell filled (a void run closes) and opened (one
/// splits), a swap, a row-wide wall (a cone over most of the world), then random orders.
fn orders(c: &Config) -> Vec<Vec<CellEdit>> {
    let mut list = vec![
        vec![ce(52, 8, 10, Material::Rock)],
        vec![ce(52, 8, 10, Material::Air)],
        vec![ce(31, 3, 9, Material::Air), ce(32, 3, 9, Material::Air), ce(32, 2, 9, Material::Air)],
        vec![ce(10, 2, 5, Material::Soil)],
        vec![ce(20, 1, 12, Material::Air)],
        vec![ce(5, 1, 3, Material::Rock), ce(5, 1, 3, Material::Soil), ce(6, 1, 3, Material::Bedrock)],
        (0..64).map(|x| ce(x, 7, 4, Material::Rock)).collect(),
        (0..64).map(|x| ce(x, 7, 4, Material::Air)).collect(),
    ];
    let mut rng = Rng(0x7E44_A1E5);
    for _ in 0..8 {
        list.push(random_order(&mut rng, c));
    }
    list
}

/// The sky memo after each order reads, at every face, what a fresh world computes — the
/// memo filled at every face before each order, so a slot the cone missed would be read
/// stale. A floating block high over the open pit must clear faces on the pit floor a cone
/// of `dy · cot 30°` away. Orders small enough to stay local must actually do so (the memo
/// moves to the new version without a global clear), or this would test only the fallback.
/// Catches a cone too narrow or too short, a cone that does not wrap the seam, and the memo
/// following the version without clearing the cone.
#[test]
fn the_sky_memo_after_orders_reads_as_a_fresh_world() {
    let mut w = hills();
    let c = w.config.clone();
    let mut before = fill_memo(&w);
    let mut local = 0;
    for (k, order) in orders(&c).iter().enumerate() {
        let got = w.apply_batch(order);
        if got.changed == 0 {
            continue;
        }
        local += usize::from(w.sky_memo.data.version.load(std::sync::atomic::Ordering::Relaxed) == w.terrain_version);
        let memo = fill_memo(&w);
        let fresh = World::load(&w.save()).expect("round trip");
        let truth = fill_memo(&fresh);
        let stale = memo.iter().zip(&truth).position(|(a, b)| a != b);
        if let Some(i) = stale {
            let (x, z, y) = (i % 64, (i / 64) % 20, i / (64 * 20));
            panic!("order {k}: face ({x}, {y}, {z}) reads {} through the memo, {} fresh", memo[i], truth[i]);
        }
        if k == 0 {
            // Fixture: the block changed some pit-floor face 12 or more columns off.
            let far = (0..20usize).any(|z| (40..=64 - 12).filter(|x| 52 - x >= 12).any(|x| truth[z * 64 + x] != before[z * 64 + x]));
            assert!(far, "fixture: the block shades a pit-floor face 12+ columns away");
        }
        before = truth;
    }
    assert!(local >= 4, "fixture: small orders followed locally ({local})");
}

/// The void runs, patched column by column after each order (`patch_void_runs`), equal a
/// whole build of a fresh world: runs, offsets, row masks and sky floors. Orders that keep
/// every column's run count and ones that change it (a cave closed, a ledge dug) both come.
/// Catches a column missed (an edit across the seam or chunk border), a splice that shifts
/// the other columns' runs, a stale mask word or sky floor, and a patch that reports success
/// for an order it did not apply.
#[test]
fn void_runs_patched_after_orders_equal_a_whole_build() {
    let mut w = hills();
    let c = w.config.clone();
    w.ensure_void_runs();
    let mut patched = 0;
    for (k, order) in orders(&c).iter().enumerate() {
        w.apply_batch(order);
        patched += usize::from(w.patch_void_runs());
        w.ensure_void_runs();
        let mut fresh = World::load(&w.save()).expect("round trip");
        fresh.ensure_void_runs();
        let (a, b) = (&w.void_runs, &fresh.void_runs);
        assert_eq!(a.offset, b.offset, "order {k}: offsets");
        assert_eq!(a.runs, b.runs, "order {k}: runs");
        assert_eq!(a.mask, b.mask, "order {k}: masks");
        assert_eq!(a.sky_floor, b.sky_floor, "order {k}: sky floors");
    }
    assert!(patched >= 8, "fixture: most orders patched locally ({patched})");
}

#[test]
fn shared_sky_survives_digs_fills_lends_restores_and_saves() {
    use std::sync::Arc;
    use crate::memory::{HeapBytes, Report};
    let mut live = hills();
    let mut copy = live.clone();
    let mut lend = crate::WaterLend::default();
    let copy_id = copy.sky_memo.id();
    let mut snapshot = fill_memo(&live);
    copy.take_readable_from(&mut live, &mut lend);
    assert!(Arc::ptr_eq(&live.sky_memo.data, &copy.sky_memo.data));
    assert_eq!(copy.sky_memo.id(), copy_id);
    live.restore_water_from(&copy, &mut lend, 1);
    let mut report = Report::default();
    live.sky_memo.heap_bytes(&mut report, "live");
    let one = report.total();
    println!("SKY_BYTES before={} after={one}", live.config.cells() * 16);
    copy.sky_memo.heap_bytes(&mut report, "copy");
    assert_eq!(report.total(), one, "shared allocation counted once");
    assert_eq!(report.rows["live.slots.values"].allocated, live.config.width as usize * live.config.depth as usize * SKY_SEGMENT_ROWS * 8);
    for order in orders(&live.config).into_iter().take(6) {
        // The old read copy remains valid even while live invalidates its own memo.
        std::thread::scope(|scope| {
            let reader = scope.spawn(|| fill_memo(&copy));
            live.apply_batch(&order);
            assert_eq!(reader.join().unwrap(), snapshot);
        });
        assert!(!Arc::ptr_eq(&live.sky_memo.data, &copy.sky_memo.data));
        assert_eq!(fill_memo(&copy), snapshot);
        let saved = live.save();
        let fresh = World::load(&saved).expect("round trip");
        assert_eq!(live, fresh);
        let truth = fill_memo(&fresh);
        snapshot = fill_memo(&live);
        assert_eq!(snapshot, truth, "shared cache agrees with cold direct rays");
        copy.take_readable_from(&mut live, &mut lend);
        assert!(Arc::ptr_eq(&live.sky_memo.data, &copy.sky_memo.data));
        assert_eq!(fill_memo(&copy), snapshot);
        live.restore_water_from(&copy, &mut lend, 1);
        assert_eq!(fill_memo(&live), snapshot);
        live.tick += 1;
    }
}

#[test]
fn shared_sky_lazy_reset_does_not_mix_versions_during_detach() {
    let mut live = hills();
    let _ = fill_memo(&live);
    // A broad cone leaves the warm slots at the previous version until a reader
    // clears them. Lend that lazy memo, then edit while the old reader fills it.
    let roof: Vec<_> = (0..live.config.width).map(|x| ce(i64::from(x), 8, 10, Material::Rock)).collect();
    live.apply_batch(&roof);
    assert_ne!(live.sky_memo.data.version.load(std::sync::atomic::Ordering::Relaxed), live.terrain_version);
    let truth = fill_memo(&World::load(&live.save()).unwrap());
    let mut copy = live.clone();
    let mut lend = crate::WaterLend::default();
    copy.take_readable_from(&mut live, &mut lend);
    live.restore_water_from(&copy, &mut lend, 1);
    std::thread::scope(|scope| {
        let reader = scope.spawn(|| fill_memo(&copy));
        live.apply_batch(&[ce(52, 8, 10, Material::Air)]);
        assert_eq!(reader.join().unwrap(), truth);
    });
    assert_eq!(fill_memo(&live), fill_memo(&World::load(&live.save()).unwrap()));
}

#[test]
fn sky_paths_keep_every_quarter_step_cell_on_wrapped_terrain() {
    let mut w = World::empty(crate::fixture::torus(7, 137, 5));
    let v = w.view();
    // Translating the floating-point height by an integer row must not move a
    // sample into the next row. The largest translation has the coarsest spacing.
    let mut steps = 0;
    for (path, (dx, dy, dz, _)) in SKY_PATHS.iter().zip(RAY_FAN) {
        let mut expected = Vec::new();
        for k in 1u32.. {
            let t = f64::from(k) * RAY_STEP;
            let face = (0, SKY_PATH_ROWS - 1, 2);
            let (x, h, z) = v.torus_sample(face, (dx, dy, dz), t);
            let rise = h.floor() as u32 - SKY_PATH_ROWS;
            if rise >= SKY_PATH_ROWS {
                break;
            }
            expected.push((x, rise, z));
        }
        steps += expected.len();
        expected.dedup();
        let actual = path.iter().map(|&(x, rise, z)| {
            (i64::from(x), u32::from(rise), (2 + i64::from(z)).rem_euclid(5) as u32)
        });
        assert!(actual.eq(expected));
    }
    let cells: usize = SKY_PATHS.iter().map(Vec::len).sum();
    assert!(cells < steps);

    // Compare individual rays, so a miss cannot cancel a false hit of equal weight.
    let check = |w: &World| {
        let v = w.view();
        for (x, z) in [(-1, 0), (0, 4), (3, 2), (6, 0), (14, 4)] {
            for y in [0, 1, 32, 126, 127, 135] {
                for (path, (dx, dy, dz, _)) in SKY_PATHS.iter().zip(RAY_FAN) {
                    assert_eq!(v.sky_path_open(x, y + 1, z, path),
                        v.ray_escapes_torus((x, y, z), (dx, dy, dz)), "{x} {y} {z} / {dx} {dy} {dz}");
                }
            }
        }
    };
    check(&w);
    w.apply_batch(&[ce(0, 1, 0, Material::Rock), ce(6, 2, 4, Material::Rock),
        ce(2, 37, 3, Material::Rock), ce(3, 128, 2, Material::Rock), ce(0, 136, 4, Material::Rock)]);
    check(&w);
}

#[test]
fn sky_paged_allocates_only_queried_column_segments() {
    use crate::memory::{HeapBytes, Report};
    let w = World::empty(Config { width: 8, depth: 4, height: 35, ..Config::default() });
    assert!(w.sky_memo.data.slots.get().is_none());
    for y in [0, 15, 16, 31, 32, 33] {
        let view = w.view();
        assert_eq!(view.sky_visibility(3, y, 2), view.sky_visibility_direct(3, y, 2));
    }
    let pages = w.sky_memo.data.slots.get().unwrap();
    assert_eq!(pages.segments.iter().filter(|s| s.get().is_some()).count(), 3);
    let mut report = Report::default();
    w.sky_memo.heap_bytes(&mut report, "sky");
    assert_eq!(report.rows["sky.slots.values"].allocated, 3 * SKY_SEGMENT_ROWS * 8);
    println!("SKY_PAGED_BYTES dense={} paged={}", w.config.cells() * 8, report.total());
}

#[test]
fn sky_paged_parallel_reads_match_direct_across_segments_edits_and_lends() {
    let mut live = World::empty(Config { width: 8, depth: 4, height: 35, ..Config::default() });
    let roof: Vec<_> = (0..8).flat_map(|x| (0..4).map(move |z| ce(x, 17, z, Material::Rock))).collect();
    live.apply_batch(&roof);
    let mut copy = live.clone();
    let mut lend = crate::WaterLend::default();
    let check = |world: &World| std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let view = world.view();
                for y in 0..world.config.height {
                    for z in 0..world.config.depth {
                        for x in -1..=i64::from(world.config.width) {
                            assert_eq!(view.sky_visibility(x, y, z), view.sky_visibility_direct(x, y, z), "({x},{y},{z})");
                        }
                    }
                }
            });
        }
    });
    for order in [vec![], vec![ce(0, 17, 2, Material::Air), ce(7, 17, 2, Material::Air)], vec![ce(3, 32, 1, Material::Rock)]] {
        live.apply_batch(&order);
        check(&live);
        check(&copy);
        copy.take_readable_from(&mut live, &mut lend);
        check(&copy);
        live.restore_water_from(&copy, &mut lend, 1);
        live.tick += 1;
    }
}

#[test]
fn material_share_detaches_for_digs_and_doors_and_rejoins_on_lend() {
    use std::sync::Arc;
    use crate::memory::{HeapBytes, Report};
    let mut live = hills();
    let mut copy = live.clone();
    let mut lend = crate::WaterLend::default();
    assert!(Arc::ptr_eq(&live.material, &copy.material));
    // No-op material commands must not allocate a terrain copy.
    live.apply_batch(&[ce(52, 8, 10, Material::Air)]);
    assert!(Arc::ptr_eq(&live.material, &copy.material));
    for material in [Material::Rock, Material::Air, Material::Door, Material::StoneWall, Material::Door, Material::Air] {
        let old = copy.material.as_ref().clone();
        std::thread::scope(|scope| {
            let reader = scope.spawn(|| assert_eq!(copy.view().material, old));
            live.apply_batch(&[ce(52, 8, 10, material)]);
            reader.join().unwrap();
        });
        assert!(!Arc::ptr_eq(&live.material, &copy.material));
        assert_eq!(*copy.material, old, "an old read copy is an immutable snapshot");
        let decoded = World::load(&live.save()).unwrap();
        assert_eq!(decoded.material, live.material);
        copy.take_readable_from(&mut live, &mut lend);
        assert!(Arc::ptr_eq(&live.material, &copy.material));
        assert_eq!(copy.view().material, live.view().material);
        assert_eq!(copy.solid.bits, live.solid.bits);
        live.restore_water_from(&copy, &mut lend, 1);
        live.tick += 1;
    }
    let mut report = Report::default();
    live.material.heap_bytes(&mut report, "live");
    let one = report.total();
    copy.material.heap_bytes(&mut report, "copy");
    assert_eq!(report.total(), one, "shared terrain counted once");
    println!("MATERIAL_SHARE_BYTES before={} after={one}", live.material.capacity() * 2);
    // Arc serialization has exactly the previous Vec wire representation.
    assert_eq!(postcard::to_stdvec(&live.material).unwrap(), postcard::to_stdvec(&*live.material).unwrap());
    drop(copy);
    let unique = Arc::as_ptr(&live.material);
    live.apply_batch(&[ce(52, 8, 10, Material::Rock)]);
    assert_eq!(Arc::as_ptr(&live.material), unique, "unshared terrain edits stay in place");
}
