//! RB-UNTANGLE-3: Astra's second review of the pack/presenter split, on explicit packets and
//! meshes (CPU).
//!
//! Contract (`prepared.rs`): chunk meshes wait and are handed to the core in groups of
//! touching chunks (x round the ring, z round a torus), kept together through coalescing and
//! never split across frames; a whole packet absorbed into a later incremental one keeps the
//! later one's class bricks; whole meshes the pack makes with no snapshot reach the presenter
//! once it holds the packet they are of; a whole volume reaches the presenter as two copies it
//! only moves; the pack lane wakes for work with no snapshot. Oracles: chunk sets, classes of
//! the cells worked from scratch (`Solid::from_cells`), texels worked by hand.
#![forbid(unsafe_code)]

use super::*;
use cubarium_gpu::wgpu_backend::mesh_core::MeshPrep;

/// The touching chunks of one packet go together; touching across the ring's seam (x) and,
/// on a torus only, across z; a later packet's chunk that touches (or is) a waiting group's
/// joins it (the newer mesh per chunk); a group over the frame's budget is handed over whole
/// to be staged, never split. Rejects a seam's two sides landing in different frames.
#[test]
fn seams_land_together_through_coalescing() {
    // 128 × 16 × 64: 8 × 1 × 4 chunks.
    let mut ring = PendingMeshes::default();
    ring.set_grid((128, 16, 64), false);
    ring.merge(&CoreShape::Nothing, None, vec![([0, 0, 0], quads(1, 1)), ([5, 0, 0], quads(2, 1)), ([7, 0, 0], quads(3, 1)), ([0, 0, 3], quads(4, 1))], true);
    let mut groups = ring.group_chunks();
    groups.iter_mut().for_each(|g| g.sort());
    assert_eq!(groups, vec![vec![[0, 0, 0], [7, 0, 0]], vec![[5, 0, 0]], vec![[0, 0, 3]]], "x wraps on a ring, z does not");
    let mut torus = PendingMeshes::default();
    torus.set_grid((128, 16, 64), true);
    torus.merge(&CoreShape::Nothing, None, vec![([0, 0, 0], quads(1, 1)), ([0, 0, 3], quads(4, 1))], true);
    assert_eq!(torus.group_chunks().len(), 1, "z wraps on a torus");

    // Coalescing: a later chunk touching the waiting [5] group joins it, as does one that is
    // a chunk of it (newer mesh kept); one far away waits alone.
    ring.merge(&CoreShape::Nothing, None, vec![([4, 0, 0], quads(5, 1)), ([5, 0, 0], quads(6, 1)), ([2, 0, 2], quads(7, 1))], true);
    let groups = ring.group_chunks();
    assert_eq!(groups.len(), 4);
    assert_eq!(groups[1], vec![[5, 0, 0], [4, 0, 0]], "the touching chunk left its seam partner");
    assert_eq!(ring.waiting(), (6, 6), "a chunk's mesh counted twice");
    // Two groups bridged by one newer chunk become one, at the earlier's place.
    ring.merge(&CoreShape::Nothing, None, vec![([3, 0, 1], quads(8, 1))], true);
    let groups = ring.group_chunks();
    assert_eq!(groups.len(), 3, "a chunk touching two groups left them apart");
    assert!(groups[1].contains(&[4, 0, 0]) && groups[1].contains(&[2, 0, 2]) && groups[1].contains(&[3, 0, 1]));

    // Budget 2 quads: [0, 7] (2) then nothing more fits beside it; the 4-chunk group goes
    // alone, staged, whole.
    let b = ring.batch(2, (128, 16, 64), false);
    assert_eq!(b.group_chunks().iter().map(Vec::len).collect::<Vec<_>>(), vec![2]);
    let b = ring.batch(2, (128, 16, 64), false);
    assert!(b.meshes.is_empty());
    let staged = b.staged.expect("the big group staged");
    assert_eq!(staged.len(), 4, "a group split across frames");
    let tag = staged.iter().find(|(c, _)| *c == [5, 0, 0]).map(|(_, m)| tag_of(m));
    assert_eq!(tag, Some(6), "the older mesh of a chunk survived");
}

/// 32 × 16 × 16, rock below y 4.
fn floor() -> Vec<[u8; 4]> {
    let (w, h, d) = (32u32, 16u32, 16u32);
    let mut out = vec![[0u8; 4]; (w * h * d) as usize];
    for z in 0..d {
        for y in 0..4 {
            for x in 0..w {
                out[((z * h + y) * w + x) as usize] = [1, 0, 0, 0];
            }
        }
    }
    out
}

/// **Astra P2.4: full → delta keeps the delta's classes.** Packet A is whole (classes and
/// meshes of the floor); packet B digs (20, 3, 9) (brick 10) with its chunk meshes. B absorbs
/// A unadopted. The presenter installs the whole, then brings its classes up under what
/// follows: the classes equal those of B's cells worked from scratch. Rejects B's class bricks
/// lost under A's whole (A's classes kept: a later fallback remesh brings the rock back).
#[test]
fn a_whole_absorbed_into_a_delta_keeps_the_deltas_classes() {
    let dims = (32, 16, 16);
    let a_cells = floor();
    let mut prep = MeshPrep::new([32, 16, 16], false, &a_cells);
    let whole_a = prep.whole();
    let mut b_cells = a_cells.clone();
    b_cells[((9 * 16 + 3) * 32 + 20) as usize] = [0; 4];
    let meshes_b = prep.update(&b_cells, &[([16, 0, 8], [8, 8, 8])]);
    assert!(!meshes_b.is_empty(), "fixture: the dig meshes nothing");
    let volume = 32 * 16 * 16;
    let mut a = Prepared::bare(1, vec![VoxelTexel::default(); volume], Carried { full: true, bricks: Vec::new() });
    a.set_shape(CoreShape::Whole, Vec::new());
    a.set_whole(whole_a);
    let mut b = Prepared::bare(1, vec![VoxelTexel::default(); cubarium_gpu::voxel::BRICK_TEXELS], Carried { full: false, bricks: vec![10] });
    b.set_shape(CoreShape::Bricks(vec![10]), meshes_b);
    b.absorb(a, dims);
    assert_eq!(b.shape, CoreShape::Whole);
    assert_eq!(b.after_whole, vec![10], "the delta's class bricks were lost under the whole");

    let mut pending = PendingMeshes::default();
    pending.set_grid(dims, false);
    pending.merge(&b.shape, b.whole.take(), std::mem::take(&mut b.meshes), true);
    pending.add_bricks(&b.after_whole);
    let first = pending.batch(INSTALL_QUADS, dims, false);
    let mut classes = first.whole.expect("the whole first").classes;
    assert!(first.boxes.is_empty(), "class boxes brought up before the whole replaced them");
    assert!(pending.batch(INSTALL_QUADS, dims, true).is_empty(), "work while the whole stages");
    let next = pending.batch(INSTALL_QUADS, dims, false);
    classes.reload(&b_cells, Some(&next.boxes));
    assert!(classes == Solid::from_cells([32, 16, 16], &b_cells), "the core's classes are not the cells'");
    assert!(!next.meshes.is_empty(), "the delta's meshes were lost");
}

/// **Astra P1.2: whole meshes asked while paused reach the presenter.** Made with no packet:
/// kept until the presenter holds the packet they are of (packet 1), then handed over once.
/// Made while that packet still waits: they go into it (superseding its chunk meshes). Made
/// before a newer packet is published: the newer carries them, its own chunk meshes after
/// them, an older absorbed packet's chunk meshes dropped. Another world's: dropped. Rejects
/// whole meshes waiting for a snapshot that never comes, or applied on the wrong packet.
#[test]
fn whole_meshes_asked_while_paused_reach_the_presenter() {
    let h = Handover::default();
    h.reset(1, DIMS);
    h.publish(packet(1, &world([1, 1]), Some(&[0])));
    let p = h.take(1, 0).unwrap();
    assert_eq!(p.seq, 1);
    h.publish_whole(1, Box::new(whole(5)));
    assert!(h.take_whole(1, 0).is_none(), "handed over before its packet was adopted");
    assert_eq!(h.take_whole(1, 1).map(|w| tag_of(&w.meshes[0].1)), Some(5));
    assert!(h.take_whole(1, 1).is_none(), "handed over twice");

    let mut p2 = packet(1, &world([1, 1]), Some(&[1]));
    p2.set_shape(CoreShape::Nothing, vec![([1, 0, 0], quads(6, 1))]);
    h.publish(p2);
    h.publish_whole(1, Box::new(whole(7)));
    assert!(h.take_whole(1, 1).is_none() && h.take_whole(1, 2).is_none(), "kept beside the packet it belongs in");
    let p = h.take(1, 1).unwrap();
    assert_eq!(p.whole().map(|w| tag_of(&w.meshes[0].1)), Some(7));
    assert!(p.meshes().is_empty(), "older chunk meshes kept beside the whole");

    h.publish_whole(1, Box::new(whole(8)));
    let mut p3 = packet(1, &world([1, 1]), Some(&[0]));
    p3.set_shape(CoreShape::Nothing, vec![([1, 0, 0], quads(9, 1))]);
    h.publish(p3);
    let p = h.take(1, 2).unwrap();
    assert_eq!(p.whole().map(|w| tag_of(&w.meshes[0].1)), Some(8), "the newer packet dropped the whole");
    assert_eq!(p.meshes().iter().map(|(_, m)| tag_of(m)).collect::<Vec<_>>(), vec![9], "its own meshes lost");
    assert!(h.take_whole(1, 3).is_none());

    let mut p4 = packet(1, &world([1, 1]), Some(&[0]));
    p4.set_shape(CoreShape::Nothing, vec![([0, 0, 0], quads(10, 1))]);
    h.publish(p4);
    h.take(1, 0).map(|_| panic!("a packet on the wrong base"));
    let p4 = h.take(1, 3).unwrap();
    h.give_back(p4);
    h.publish_whole(1, Box::new(whole(11)));
    let mut p5 = packet(1, &world([1, 1]), Some(&[1]));
    p5.set_shape(CoreShape::Nothing, vec![([1, 0, 0], quads(12, 1))]);
    h.publish(p5);
    let p = h.take(1, 3).unwrap();
    assert_eq!(p.whole().map(|w| tag_of(&w.meshes[0].1)), Some(11));
    assert_eq!(p.meshes().iter().map(|(_, m)| tag_of(m)).collect::<Vec<_>>(), vec![12], "an older chunk mesh outlived the whole");

    h.publish_whole(2, Box::new(whole(13)));
    assert!(h.take_whole(1, 5).is_none() && h.take_whole(2, 5).is_none(), "another world's whole kept");
}

/// **Astra P1.3: a whole volume reaches the presenter as copies it only moves.** A merge
/// past a quarter of the bricks (both of DIMS's two) goes whole from the pack's texels; a
/// whole packet carries a second copy (the renderer's store); an older whole under a newer
/// brick packet keeps the copy equal to the merged volume. Rejects a whole volume the
/// presenter would have to copy out of its own texels, or a store copy behind the texels.
#[test]
fn a_whole_volume_reaches_the_presenter_as_moved_copies() {
    let h = Handover::default();
    h.reset(1, DIMS);
    let master = world([2, 3]);
    h.publish_with(packet(1, &master, Some(&[0, 1])), &master);
    let p = h.take(1, 0).unwrap();
    assert!(p.carried.full, "a dense merge went as bricks");
    assert!(p.voxels() == master.as_slice() && p.stage == master, "the volume or its store copy is not the texels");

    let older = world([4, 3]);
    h.publish_with(packet(1, &older, None), &older);
    let newer = world([4, 5]);
    // Packet 3 carries brick 1 only; the master passed is its world (the merge is whole).
    h.publish_with(packet(1, &newer, Some(&[1])), &newer);
    let p = h.take(1, 1).unwrap();
    assert!(p.carried.full);
    assert!(p.voxels() == newer.as_slice(), "the merged volume lost a brick");
    assert!(p.stage == newer, "the store copy is behind the merged volume");
}

/// **Astra P1.2: the pack lane wakes for work with no snapshot.** Poked with nothing posted,
/// the pack thread's wait returns (no snapshot held); with nothing poked it waits out its
/// retry. Rejects a pack thread asleep until the next snapshot (a paused world posts none).
#[test]
fn the_pack_lane_wakes_without_a_snapshot() {
    let lane = super::super::hosted::PackLane::<u32>::default();
    let mut held = None;
    lane.poke();
    let at = Instant::now();
    assert!(lane.wait(&mut held, None));
    assert!(held.is_none() && at.elapsed() < Duration::from_secs(1), "the poke did not wake the wait");
    lane.quit();
    assert!(!lane.wait(&mut held, None));
}
