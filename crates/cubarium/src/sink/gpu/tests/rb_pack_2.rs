//! RB-PACK-2: the snapshot's soil buckets follow the soil's journal (Astra P2 items 3 and 5).
#![forbid(unsafe_code)]

use super::super::*;
use cubarium_voxel::water;

pub(super) fn bed() -> World {
    let c = Config {
        width: 32,
        height: 20,
        depth: 10,
        voxel_m: 0.125,
        initial_aquifer_head_m: 0.0,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        closed_water_budget: false,
        ..Config::default()
    };
    let mut mat = vec![Material::Air; c.cells()];
    for z in 0..c.depth {
        for x in 0..c.width {
            mat[c.index(i64::from(x), 0, z)] = Material::Bedrock;
            for y in 1..=9 {
                mat[c.index(i64::from(x), y, z)] = Material::Soil;
            }
        }
    }
    let mut w = World::from_terrain(c, mat).unwrap();
    water::begin(&mut w);
    w
}

pub(super) fn soak(w: &mut World, x: u32, z: u32) {
    let volume_m3 = 0.4 * w.config().voxel_volume();
    w.apply(Command::AddWater { x: i64::from(x), y: 10, z, volume_m3 });
    water::infiltrate(w, 1.0, 1);
}

/// A recycled snapshot whose soil the journal says has not moved since the copy it holds
/// takes no new copy (its copy keeps its number), while the mirror's buckets stay the
/// world's; a sparse soil change then brings the snapshot forward (a new copy) and the
/// mirror takes it: still the world's, cell for cell. Also a whole fill, a sparse change
/// and a refill before any mirror took it in (Astra P2 item 3) leave the snapshot's soil the
/// world's at the refill.
#[test]
fn an_unmoved_soil_is_not_copied_again_and_a_moved_one_arrives_whole() {
    let mut w = bed();
    soak(&mut w, 5, 5);
    let (f, a) = (Flora::new(FloraConfig::default()), Fauna::new(FaunaConfig::default()));
    let mut copier = snapshot::SnapshotCopier::new(16);
    let (mut mirror, mut snap) = (Mirror::default(), PackSnapshot::default());
    let mut round = |copier: &mut snapshot::SnapshotCopier, snap: &mut PackSnapshot, w: &World| -> u64 {
        copier.fill(&w.view(), f.view(), a.view(), snap);
        let filled = snap.soil_copy();
        mirror.apply(snap);
        mirror.packed();
        assert_eq!(mirror.differs_from(&w.view()), None, "the mirror holds the world's water");
        filled
    };
    round(&mut copier, &mut snap, &w);
    round(&mut copier, &mut snap, &w);
    // The snapshot now holds the mirror's older copy, of the same soil.
    let held = snap.soil_copy();
    assert!(held > 0, "fixture: a copy came back");
    assert_eq!(round(&mut copier, &mut snap, &w), held, "nothing moved: no copy made");
    soak(&mut w, 20, 3);
    assert!(round(&mut copier, &mut snap, &w) > held, "the soil moved: a new copy");

    // Whole, then sparse, then refilled before a mirror took it in.
    let (mut copier, mut snap, mut mirror) = (snapshot::SnapshotCopier::new(16), PackSnapshot::default(), Mirror::default());
    copier.fill(&w.view(), f.view(), a.view(), &mut snap);
    soak(&mut w, 9, 7);
    copier.fill(&w.view(), f.view(), a.view(), &mut snap);
    mirror.apply(&mut snap);
    assert_eq!(mirror.differs_from(&w.view()), None, "the refill carries the soil of its tick");
}
