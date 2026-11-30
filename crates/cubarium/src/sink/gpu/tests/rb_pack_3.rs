//! RB-PACK-3: the snapshot's soil copy trusts only a journal that can say (Astra's re-check
//! of RB-PACK-2), and recycled snapshots come through a world replacement, a terrain
//! relayout and an expired journal history holding the live world's soil and free water.
#![forbid(unsafe_code)]

use super::super::*;
use super::rb_pack_2::{bed, soak};
use cubarium_voxel::{CellEdit, water};

/// **A clone's withdrawal reaches a refilled snapshot.** A clone's soil journal is unfitted
/// until its first water phase: it marks nothing and its key stays put, so the key alone
/// cannot say the soil is unmoved. Fill a snapshot from the clone, withdraw pore water,
/// refill before any water phase: the snapshot (and the mirror that takes it) holds the
/// clone's soil after the withdrawal.
#[test]
fn a_clones_unjournalled_withdrawal_reaches_a_refilled_snapshot() {
    let mut w = bed();
    soak(&mut w, 5, 5);
    let mut c = w.clone();
    let key = c.view().soil_water_key().expect("fixture: the clone has soil");
    assert!(c.view().soil_water_changes_since(key).is_none(), "fixture: a clone's journal cannot say");
    let (f, a) = (Flora::new(FloraConfig::default()), Fauna::new(FaunaConfig::default()));
    let mut copier = snapshot::SnapshotCopier::new(16);
    let mut snap = PackSnapshot::default();
    copier.fill(&c.view(), f.view(), a.view(), &mut snap);
    let took = c.apply(Command::WithdrawPore { x: 5, y: 9, z: 5, volume_m3: 1e-5 });
    assert!(took < 0.0, "fixture: the withdrawal took unsaturated pore water ({took})");
    assert_eq!(c.view().soil_water_key(), Some(key), "fixture: the unfitted journal's key did not move");
    copier.fill(&c.view(), f.view(), a.view(), &mut snap);
    assert!(snap.soil_buckets() == c.view().soil().unwrap(), "the refilled snapshot holds the withdrawal");
    let mut mirror = Mirror::default();
    mirror.apply(&mut snap);
    assert_eq!(mirror.differs_from(&c.view()), None, "the mirror holds the clone's soil");
}

/// Three snapshots recycled through one copier and one mirror, as the app rotates them.
struct Ring {
    copier: snapshot::SnapshotCopier,
    mirror: Mirror,
    snaps: Vec<PackSnapshot>,
    flora: Flora,
    fauna: Fauna,
}

impl Ring {
    fn new() -> Ring {
        Ring {
            copier: snapshot::SnapshotCopier::new(16),
            mirror: Mirror::default(),
            snaps: (0..3).map(|_| PackSnapshot::default()).collect(),
            flora: Flora::new(FloraConfig::default()),
            fauna: Fauna::new(FaunaConfig::default()),
        }
    }

    /// Fill snapshot `k` from `w`, check it, hand it to the mirror, check the mirror.
    fn fill(&mut self, k: usize, w: &World, what: &str) {
        let snap = &mut self.snaps[k];
        self.copier.fill(&w.view(), self.flora.view(), self.fauna.view(), snap);
        assert!(snap.soil_buckets() == w.view().soil().unwrap(), "{what}: snapshot {k}'s soil is the world's");
        self.mirror.apply(snap);
        self.mirror.packed();
        assert_eq!(self.mirror.differs_from(&w.view()), None, "{what}: through snapshot {k}");
    }

    /// Each snapshot once, in turn.
    fn turn(&mut self, w: &World, what: &str) {
        for k in 0..self.snaps.len() {
            self.fill(k, w, what);
        }
    }
}

/// Free water left standing on top of the soil at `(x, z)`.
fn puddle(w: &mut World, x: i64, z: u32) {
    let volume_m3 = 0.3 * w.config().voxel_volume();
    w.apply(Command::AddWater { x, y: 10, z, volume_m3 });
}

/// **Recycled snapshots hold the live world's soil and free water through a world
/// replacement, a terrain relayout and an expired journal history** (Astra's re-check of
/// RB-PACK-2: its reuse test held one fitted world). Every snapshot of a ring of three is
/// refilled after each and checked, then handed to the mirror and the mirror checked.
#[test]
fn recycled_snapshots_hold_the_world_through_replacement_relayout_and_expired_history() {
    let mut ring = Ring::new();
    let mut w = bed();
    soak(&mut w, 5, 5);
    puddle(&mut w, 7, 2);
    ring.turn(&w, "the first world");
    ring.turn(&w, "the first world again");

    // Another world, then the first one back with its soil moved meanwhile.
    let mut other = bed();
    soak(&mut other, 20, 3);
    puddle(&mut other, 25, 8);
    ring.turn(&other, "the replacement");
    soak(&mut w, 12, 6);
    ring.turn(&w, "the first world back");

    // A terrain relayout: a soil cell dug out and one made, so the buckets' layout moves.
    let before = w.view().terrain_version;
    w.apply_batch(&[
        CellEdit { x: 14, y: 9, z: 4, material: Material::Air },
        CellEdit { x: 18, y: 10, z: 4, material: Material::Soil },
    ]);
    water::begin(&mut w);
    assert_ne!(w.view().terrain_version, before, "fixture: the terrain moved");
    ring.turn(&w, "after the relayout");
    soak(&mut w, 16, 4);
    ring.turn(&w, "a soak after the relayout");

    // History expiry: snapshot 2 is parked while the soil moves more versions than the
    // journal keeps; the other two keep rotating.
    let parked = w.view().soil_water_key().unwrap();
    let rows = cubarium_voxel::water_journal::JOURNAL_VERSIONS as u32 + 6;
    for i in 0..rows {
        let (x, z) = (i64::from(i % 30), (i / 30) * 3 % 10);
        assert!(w.apply(Command::WithdrawPore { x, y: 9, z, volume_m3: 1e-7 }) <= 0.0);
        soak(&mut w, (i * 7) % 32, (i * 3) % 10);
        ring.fill((i % 2) as usize, &w, "rotating while one is parked");
    }
    assert!(w.view().soil_water_changes_since(parked).is_none(), "fixture: the parked key is past the journal's history");
    ring.fill(2, &w, "the parked snapshot");
    ring.turn(&w, "after the parked one");
}
