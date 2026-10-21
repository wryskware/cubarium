//! TERRAIN-EDITS (independent tests): the GPU snapshot's terrain after digs. Every snapshot
//! holds the world's material at its fill exactly — including snapshots still in flight
//! while later ones are filled from the copier's two buffers — and its dirty-brick list
//! `(from, bricks)` covers every cell that differs from terrain `from`, `from` being what
//! the mirror last took; a list the record cannot give is `None` (take the terrain whole).
//!
//! The brick numbering is the documented one (`bx + bw · (by + bh · bz)`, bricks of
//! `cubarium_gpu::voxel::BRICK` cells); expected bricks are computed from the edited
//! cells by that formula, never read back from the code. No GPU device is opened.

use cubarium::sink::gpu::voxel::snapshot::{Mirror, PackSnapshot, SnapshotCopier};
use cubarium_gpu::voxel::BRICK;
use cubarium_voxel::edit_log::TERRAIN_LOG_CAP;
use cubarium_voxel::{CellEdit, Command, Config, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Flora, FloraConfig};

fn ce(x: i64, y: u32, z: u32, material: Material) -> CellEdit {
    CellEdit { x, y, z, material }
}

/// 40 × 20 × 16 rows (bricks 5 across, 2 up, 3 deep at an 8-cell brick), soil hills.
fn world() -> World {
    let mut w = World::empty(Config {
        width: 40,
        depth: 20,
        height: 16,
        voxel_m: 1.0,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        ..Config::default()
    });
    let mut order = Vec::new();
    for z in 0..20u32 {
        for x in 0..40i64 {
            for y in 1..=2 + (x as u32 + 2 * z) % 9 {
                order.push(ce(x, y, z, Material::Soil));
            }
        }
    }
    w.apply_batch(&order);
    w
}

/// The documented brick of `(x, y, z)`, `x` wrapped.
fn brick(c: &Config, x: i64, y: u32, z: u32) -> u32 {
    let x = x.rem_euclid(i64::from(c.width)) as u32;
    let (bw, bh) = (c.width.div_ceil(BRICK), c.height.div_ceil(BRICK));
    x / BRICK + bw * (y / BRICK + bh * (z / BRICK))
}

/// Every cell where `a` and `b` differ lies in one of `bricks`.
fn covered(c: &Config, a: &[Material], b: &[Material], bricks: &[u32], at: &str) {
    for (i, (p, q)) in a.iter().zip(b).enumerate() {
        if p != q {
            let (x, y, z) = c.coords(i);
            let k = brick(c, i64::from(x), y, z);
            assert!(bricks.contains(&k), "{at}: cell ({x}, {y}, {z}) changed, its brick {k} is not listed");
        }
    }
}

/// Fill, then take in: the mirror's step.
fn take(copier: &mut SnapshotCopier, mirror: &mut Mirror, w: &World, snap: &mut PackSnapshot, flora: &Flora, fauna: &Fauna) {
    copier.fill(&w.view(), flora.view(), fauna.view(), snap);
    mirror.apply(snap);
}

/// Through digs on the seam (x 0 and 39 in one order) and across a brick border (x 7 / 8, y
/// 7 / 8), a cell written twice, a snapshot refilled before the mirror took it, snapshots
/// held in flight while others are filled, a reader more than the record's cap behind, and
/// another world. Catches a patched buffer some snapshot still holds (an in-flight snapshot's
/// terrain changing under it), an edited cell left unpatched, a seam or border brick missing
/// from the list, a refilled snapshot that forgets the bricks it already owed, `from` not the
/// mirror's last version, and a list given when the record lost edits or the world changed.
#[test]
fn snapshot_terrain_and_dirty_bricks_follow_the_record() {
    let (flora, fauna) = (Flora::new(FloraConfig::default()), Fauna::new(FaunaConfig::default()));
    let mut w = world();
    let c = w.config().clone();
    let mut copier = SnapshotCopier::new(1);
    let mut mirror = Mirror::default();
    let (mut a, mut b) = (PackSnapshot::default(), PackSnapshot::default());

    take(&mut copier, &mut mirror, &w, &mut a, &flora, &fauna);
    assert!(a.dirty_bricks().is_none(), "the first snapshot of a world is whole");
    assert!(a.material() == w.view().material);
    let (v0, m0) = (w.terrain_version(), w.view().material.to_vec());

    // Order 1: the seam, a brick corner, a cell written twice.
    let order1 = [
        ce(0, 5, 3, Material::Air),
        ce(39, 5, 3, Material::Rock),
        ce(7, 7, 7, Material::Rock),
        ce(8, 8, 8, Material::Rock),
        ce(-40, 12, 19, Material::Soil),
        ce(0, 12, 19, Material::Rock),
    ];
    w.apply_batch(&order1);
    take(&mut copier, &mut mirror, &w, &mut b, &flora, &fauna);
    assert!(b.material() == w.view().material, "order 1: the snapshot's terrain is the world's");
    let (from, bricks) = b.dirty_bricks().expect("order 1: a listed order gives a brick list");
    assert_eq!(from, v0, "order 1: relative to what the mirror last took");
    for e in &order1 {
        let k = brick(&c, e.x, e.y, e.z);
        assert!(bricks.contains(&k), "order 1: ({}, {}, {})'s brick {k} is listed", e.x, e.y, e.z);
    }
    covered(&c, &m0, b.material(), bricks, "order 1");
    assert!(a.material() == &m0[..], "snapshot a, taken in, still holds terrain {v0}");
    let (v1, m1) = (w.terrain_version(), w.view().material.to_vec());

    // Order 2 into `a`, not taken in; order 3 refills it. `b` (terrain v1) stays held.
    w.apply_batch(&[ce(20, 3, 10, Material::Air), ce(31, 4, 2, Material::Rock)]);
    copier.fill(&w.view(), flora.view(), fauna.view(), &mut a);
    let m2 = w.view().material.to_vec();
    w.apply_batch(&[ce(32, 9, 15, Material::Rock), ce(15, 14, 1, Material::Soil)]);
    copier.fill(&w.view(), flora.view(), fauna.view(), &mut a);
    assert!(a.material() == w.view().material, "order 3: the refilled snapshot's terrain");
    assert!(b.material() == &m1[..], "snapshot b, still in flight, keeps terrain {v1}");
    let (from, bricks) = a.dirty_bricks().expect("order 3: still a listed change");
    assert_eq!(from, v1, "order 3: relative to the mirror's last (b), not the unapplied fill");
    covered(&c, &m1, a.material(), bricks, "orders 2 and 3 since v1");
    for (x, y, z) in [(20, 3, 10), (31, 4, 2), (32, 9, 15), (15, 14, 1)] {
        assert!(bricks.contains(&brick(&c, x, y, z)), "orders 2 and 3: ({x}, {y}, {z})'s brick");
    }
    assert!(m2 != w.view().material, "fixture: order 3 changed the terrain");
    mirror.apply(&mut a);

    // A mirror more than the record's cap behind: whole.
    for k in 0..=TERRAIN_LOG_CAP {
        let m = if k % 2 == 0 { Material::Rock } else { Material::Soil };
        w.apply(Command::SetMaterial { x: 1, y: 1, z: 1, material: m });
    }
    take(&mut copier, &mut mirror, &w, &mut b, &flora, &fauna);
    assert!(b.dirty_bricks().is_none(), "past the record's cap: whole");
    assert!(b.material() == w.view().material, "past the cap: the terrain");
    // One more order is listed again.
    w.apply_batch(&[ce(2, 2, 2, Material::Air)]);
    take(&mut copier, &mut mirror, &w, &mut a, &flora, &fauna);
    assert!(a.material() == w.view().material);
    assert!(a.dirty_bricks().is_some_and(|(_, k)| k.contains(&brick(&c, 2, 2, 2))), "listed again after the whole copy");

    // Another world at a later tick: whole.
    let mut other = World::load(&w.save()).expect("round trip");
    other.advance_tick();
    other.apply_batch(&[ce(3, 3, 3, Material::Air)]);
    take(&mut copier, &mut mirror, &other, &mut b, &flora, &fauna);
    assert!(b.dirty_bricks().is_none(), "another world: whole");
    assert!(b.material() == other.view().material, "another world: its terrain");
}
