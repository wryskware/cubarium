//! WET-STROKE: the feed's tracker follows terrain edits by the world's change record and
//! skips the soil buckets for cells with no pore space. Whatever path it takes, what it
//! holds and what it marks must be what a tracker built afresh from the same world holds,
//! across both torus seams and the corner, and whatever the record can or cannot list.
use crate::feed::{CHUNK_CELLS, ChunkData, FeedConfig, Tracker};
use cubarium_voxel::edit_log::TERRAIN_LOG_CAP;
use cubarium_voxel::{CellEdit, Material, World, fixture};

const W: u32 = 48;
const H: u32 = 16;
const D: u32 = 48;

/// A 48 × 16 × 48 torus (3 × 1 × 3 chunks): bedrock row 0, soil rows 1–3 with a rock block,
/// air above, and standing water over the soil around the corner column (0, 0), so the
/// corner's four chunks all hold water.
fn world() -> World {
    let c = fixture::torus(W, H, D);
    let mut w = fixture::shaped(c, |x, y, z| match y {
        1..=3 if (20..24).contains(&x) && (20..24).contains(&z) => Material::Rock,
        1..=3 => Material::Soil,
        _ => Material::Air,
    });
    for (x, z) in [(0, 0), (W - 1, 0), (0, D - 1), (W - 1, D - 1), (1, 1), (W - 2, 2), (3, D - 3)] {
        fixture::pour(&mut w, i64::from(x), z, 2.5);
    }
    // Let the water soak in a little: pore water for the sweep to find.
    for _ in 0..20 {
        w.step_with(1);
    }
    w
}

/// The material and free-water planes of every chunk, by chunk.
fn planes(chunks: &[ChunkData], pore: bool) -> Vec<([u32; 3], Vec<u8>)> {
    let mut out: Vec<_> = chunks
        .iter()
        .map(|c| (c.at, if pore { c.bytes.to_vec() } else { c.bytes[..2 * CHUNK_CELLS].to_vec() }))
        .collect();
    out.sort_by_key(|(at, _)| *at);
    out
}

/// The chunks whose material or free water differ between two fresh trackers' bytes.
fn changed(before: &[ChunkData], after: &[ChunkData]) -> Vec<[u32; 3]> {
    let (a, b) = (planes(before, false), planes(after, false));
    a.iter().zip(&b).filter(|(x, y)| x.1 != y.1).map(|(x, _)| x.0).collect()
}

fn edit(x: i64, y: u32, z: u32, material: Material) -> CellEdit {
    CellEdit { x, y, z, material }
}

/// Check `t` after an update against a tracker built afresh, and that it marked every chunk
/// that changed since `before` (a fresh tracker's chunks before the edits).
fn agrees(t: &mut Tracker, w: &World, before: &[ChunkData]) {
    t.update(w);
    let dirty: Vec<[u32; 3]> = t.take_dirty().iter().map(|c| c.at).collect();
    let fresh = Tracker::new(w, FeedConfig::default()).all();
    assert_eq!(planes(&t.all(), false), planes(&fresh, false), "material and free water as a fresh tracker's");
    for at in changed(before, &fresh) {
        assert!(dirty.contains(&at), "chunk {at:?} changed but was not marked (marked {dirty:?})");
    }
}

#[test]
fn edits_across_both_seams_and_the_corner_reach_the_tracker_and_its_dirty_chunks() {
    let mut w = world();
    let mut t = Tracker::new(&w, FeedConfig::default());
    let _ = t.take_dirty();
    let before = Tracker::new(&w, FeedConfig::default()).all();
    // Two batches before one update: raises under the corner's water (each corner column),
    // a cell raised and dug back out (listed twice, changed not at all), a dig through the
    // soil off the seams, and x given past the seam (it wraps).
    let (wx, wz) = (i64::from(W) - 1, D - 1);
    w.apply_batch(&[
        edit(0, 4, 0, Material::Soil),
        edit(wx, 4, 0, Material::Soil),
        edit(0, 4, wz, Material::Soil),
        edit(wx, 4, wz, Material::Soil),
        edit(1, 4, 1, Material::Soil),
    ]);
    w.apply_batch(&[
        edit(1, 4, 1, Material::Air),
        edit(30, 3, 30, Material::Air),
        edit(i64::from(W) + 2, 4, 2, Material::Soil),
    ]);
    agrees(&mut t, &w, &before);
    // The corner's four chunks all changed (the raises and the water they spilled), so the
    // check above covered both seams and the corner.
    let corners = changed(&before, &Tracker::new(&w, FeedConfig::default()).all());
    for at in [[0, 0, 0], [2, 0, 0], [0, 0, 2], [2, 0, 2]] {
        assert!(corners.contains(&at), "fixture: the corner chunk {at:?} should change");
    }
}

#[test]
fn more_edits_than_the_record_holds_are_still_all_seen() {
    let mut w = world();
    let mut t = Tracker::new(&w, FeedConfig::default());
    let _ = t.take_dirty();
    let before = Tracker::new(&w, FeedConfig::default()).all();
    // Fill rows 8.. (over the water) with rock and dig all but one cell back out: more edits than the ring
    // keeps, so the record cannot list them and the tracker must compare the grid.
    let mut fill = Vec::new();
    for y in 8..H {
        for z in 0..D {
            for x in 0..W {
                fill.push(edit(i64::from(x), y, z, Material::Rock));
            }
        }
    }
    assert!(2 * fill.len() > TERRAIN_LOG_CAP, "fixture: the edits must overflow the record");
    w.apply_batch(&fill);
    let dig: Vec<_> = fill.iter().skip(1).map(|e| CellEdit { material: Material::Air, ..*e }).collect();
    w.apply_batch(&dig);
    assert!(w.terrain_changes_since(0).is_none(), "fixture: the record has lost the first batch");
    agrees(&mut t, &w, &before);
}

#[test]
fn a_clone_edited_apart_is_compared_whole() {
    // The tracker saw `w` at v; a clone of it then took other edits than `w` did. The clone's
    // record reaches back past v, but its history is not the one the tracker saw.
    let mut w = world();
    let mut t = Tracker::new(&w, FeedConfig::default());
    let _ = t.take_dirty();
    let mut other = w.clone();
    other.apply_batch(&[edit(5, 4, 5, Material::Soil)]);
    w.apply_batch(&[edit(9, 4, 9, Material::Soil)]);
    t.update(&w);
    let _ = t.take_dirty();
    other.apply_batch(&[edit(12, 4, 12, Material::Soil)]);
    let before = Tracker::new(&w, FeedConfig::default()).all();
    agrees(&mut t, &other, &before);
}

#[test]
fn the_pore_sweep_reads_what_the_buckets_hold() {
    let w = world();
    let mut t = Tracker::new(&w, FeedConfig::default());
    let fresh = t.all();
    // A tracker's first bytes read every cell's buckets; the sweep's skip must agree.
    let pores = fresh.iter().flat_map(|c| c.bytes[2 * CHUNK_CELLS..].iter()).filter(|&&b| b > 0).count();
    assert!(pores > 0, "fixture: some soil must hold pore water");
    let mut w = w;
    for _ in 0..10 {
        w.step_with(1);
    }
    // One full sweep (`pore_sweep` updates) on still terrain and water.
    for _ in 0..FeedConfig::default().pore_sweep {
        t.update(&w);
    }
    assert_eq!(planes(&t.all(), true), planes(&Tracker::new(&w, FeedConfig::default()).all(), true));
}
