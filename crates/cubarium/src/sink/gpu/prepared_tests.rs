//! RB-UNTANGLE: the hand-over of prepared world packets, on explicit packets (CPU).
//!
//! Contract (`prepared.rs`): a packet names the packet whose state it applies to (`base`); the
//! presenter is handed only a packet on the base it holds; a packet never taken (published
//! over, or given back) is absorbed by the newer one so that applying the newer alone to the
//! presenter's texels gives the newest world, every brick either changed included; mesh,
//! shape and plane changes of the older survive the same way. Oracles: the world's texels
//! worked by hand per brick.
#![forbid(unsafe_code)]

use super::*;
use cubarium_gpu::voxel::{apply_upload, write_upload};

#[path = "prepared_rb_untangle_tests.rs"]
mod rb_untangle;

#[path = "prepared_rb_untangle_3_tests.rs"]
mod rb_untangle_3;

#[path = "prepared_rb_untangle_4_tests.rs"]
mod rb_untangle_4;

#[path = "prepared_rb3_independent_tests.rs"]
mod rb3_cpu;

/// 16 × 8 × 8: two 8³ bricks side by side in x (brick 0 at x 0..8, brick 1 at x 8..16).
const DIMS: (u32, u32, u32) = (16, 8, 8);

fn texel(v: u8) -> VoxelTexel {
    VoxelTexel([v, 0, 0, 0])
}

/// A world whose cells in brick `b` hold `values[b]`.
fn world(values: [u8; 2]) -> Vec<VoxelTexel> {
    let (w, h, d) = DIMS;
    let mut out = Vec::new();
    for _z in 0..d {
        for _y in 0..h {
            for x in 0..w {
                out.push(texel(values[(x / 8) as usize]));
            }
        }
    }
    out
}

/// A packet of `master` carrying `bricks` (or the whole volume).
fn packet(generation: u64, master: &[VoxelTexel], bricks: Option<&[u32]>) -> Box<Prepared> {
    let (w, h, d) = DIMS;
    let mut owed = BrickOwed::new(w, h, d);
    if let Some(bricks) = bricks {
        owed.taken(&Carried { full: true, bricks: Vec::new() });
        for &b in bricks {
            owed.mark(b);
        }
    }
    let (mut voxels, mut carried) = (Vec::new(), Carried::default());
    write_upload(master, w, h, d, &owed, &mut voxels, &mut carried);
    Box::new(Prepared::bare(generation, voxels, carried))
}

/// `front` with packet `p` applied, as the presenter's adoption applies it.
fn applied(front: &[VoxelTexel], p: &Prepared) -> Vec<VoxelTexel> {
    let (w, h, d) = DIMS;
    if p.carried.full {
        return p.voxels().to_vec();
    }
    let mut out = front.to_vec();
    apply_upload(p.voxels(), &p.carried, w, h, d, &mut out);
    out
}

/// **Each packet names its base, and the presenter is handed only one on its own.** Packets of
/// world 7 published in turn are numbered 1, 2 on bases 0, 1. A presenter holding 0 takes
/// packet 1; while it holds 0 it is never handed packet 2 (base 1), and once it holds 1 it is.
/// A presenter of another world is handed nothing. Rejects a packet adopted onto the wrong base.
#[test]
fn a_packet_is_handed_out_only_onto_the_base_it_names() {
    let h = Handover::default();
    h.reset(7, DIMS);
    let w0 = world([1, 1]);
    h.publish(packet(7, &w0, Some(&[0])));
    assert!(h.take(8, 0).is_none(), "another world's presenter took a packet");
    let p1 = h.take(7, 0).expect("the first packet, on base 0");
    assert_eq!((p1.seq, p1.base), (1, 0));
    h.publish(packet(7, &w0, Some(&[1])));
    assert!(h.take(7, 0).is_none(), "packet 2 (base 1) was handed to a presenter holding 0");
    assert!(h.waiting(), "the refused packet must stay waiting, not be lost");
    let p2 = h.take(7, 1).expect("packet 2 onto base 1");
    assert_eq!((p2.seq, p2.base), (2, 1));
    // A packet of an old world is dropped at publication.
    h.publish(packet(6, &w0, Some(&[0])));
    assert!(!h.waiting(), "a packet of another world was published");
}

/// **A packet published over is absorbed: its bricks still reach the presenter's texels.**
/// The presenter holds world (1, 1). Packet 1 carries brick 0 of world (2, 1); before it is
/// taken, world (2, 3) is packed and packet 2 carries brick 1 alone (brick 0 did not change
/// again). The presenter, still at base 0, is handed packet 2, now on base 0, and applying it
/// gives (2, 3): brick 0 from the absorbed packet, brick 1 from its own. Then the overlap:
/// packet 3 carries brick 0 of world (4, 3), packet 4 brick 0 of (5, 3) again, plus brick 1 of
/// (5, 6); applied, (5, 6), the newer copy of the brick both carry. Rejects a lost brick, an
/// older copy winning, or a merged packet on the wrong base.
#[test]
fn a_packet_never_taken_is_absorbed_and_every_brick_reaches_the_texels() {
    let h = Handover::default();
    h.reset(1, DIMS);
    let front = world([1, 1]);
    h.publish(packet(1, &world([2, 1]), Some(&[0])));
    h.publish(packet(1, &world([2, 3]), Some(&[1])));
    assert_eq!(h.absorbed(), 1);
    let p = h.take(1, 0).expect("the newer packet, on the older's base");
    assert_eq!((p.seq, p.base, p.absorbed), (2, 0, 1));
    let front = applied(&front, &p);
    assert!(front == world([2, 3]), "the absorbed packet's brick was lost");

    h.publish(packet(1, &world([4, 3]), Some(&[0])));
    h.publish(packet(1, &world([5, 6]), Some(&[0, 1])));
    let p = h.take(1, 2).expect("packet 4 on base 2");
    assert_eq!(p.base, 2);
    let front = applied(&front, &p);
    assert!(front == world([5, 6]), "an older copy of a brick both carry won");
}

/// **A whole volume absorbed stays whole, with the newer bricks over it.** Packet 1 carries the
/// whole world (7, 7) (a full pack); packet 2 brick 1 of (7, 8). Merged, the packet is whole
/// and is (7, 8): whatever the presenter held before is replaced. Rejects a merged packet that
/// drops the whole volume (the presenter would keep stale bricks outside the newer ones).
#[test]
fn an_absorbed_whole_volume_stays_whole() {
    let h = Handover::default();
    h.reset(1, DIMS);
    h.publish(packet(1, &world([7, 7]), None));
    h.publish(packet(1, &world([7, 8]), Some(&[1])));
    let p = h.take(1, 0).expect("the merged packet");
    assert!(p.carried.full, "the absorbed whole volume was dropped");
    assert!(applied(&world([0, 0]), &p) == world([7, 8]));
}

/// **A packet the presenter could not stage goes back, and a newer one absorbs it.** Packet 1
/// (brick 0 of (2, 1)) is taken and given back (no staging buffer free); packet 2 (brick 1 of
/// (2, 3)) is published; the presenter, still at base 0, is handed packet 2 carrying both.
/// Given back with nothing newer, the same packet is handed out again. Rejects a given-back
/// packet lost or handed out on a base it no longer applies to.
#[test]
fn a_packet_given_back_is_absorbed_by_the_next() {
    let h = Handover::default();
    h.reset(1, DIMS);
    h.publish(packet(1, &world([2, 1]), Some(&[0])));
    let p = h.take(1, 0).unwrap();
    h.give_back(p);
    let p = h.take(1, 0).expect("given back with nothing newer: handed out again");
    h.give_back(p);
    h.publish(packet(1, &world([2, 3]), Some(&[1])));
    let p = h.take(1, 0).expect("the newer packet on the given-back one's base");
    assert!(applied(&world([1, 1]), &p) == world([2, 3]));
}

/// **What an absorbed packet changed besides texels survives too.** Older: the roof plane at
/// key-move bytes [9], a shape change in brick 0 with a mesh for chunk (0, 0, 0); newer: a
/// shape change in brick 1 with meshes for chunks (0, 0, 0) (again) and (1, 0, 0). Merged: the
/// roof plane kept, both bricks' boxes, chunk (0, 0, 0) the newer's mesh and (1, 0, 0) its own.
/// A later full pack (shape whole) clears the prepared meshes (the core classes everything).
/// Rejects a lost plane, a lost mesh, an older mesh winning, or meshes kept beside a whole.
#[test]
fn an_absorbed_packets_planes_shapes_and_meshes_survive() {
    use cubarium_gpu::wgpu_backend::mesh_core::mesher::ChunkMesh;
    let mesh = |n: usize| ChunkMesh { positions: vec![[n as f32; 3]; 4], ..ChunkMesh::default() };
    let h = Handover::default();
    h.reset(1, DIMS);
    let mut older = packet(1, &world([2, 1]), Some(&[0]));
    older.set_plane(PLANE_ROOF, vec![9]);
    older.set_shape(CoreShape::Bricks(vec![0]), vec![([0, 0, 0], mesh(1))]);
    let mut newer = packet(1, &world([2, 3]), Some(&[1]));
    newer.set_shape(CoreShape::Bricks(vec![1]), vec![([0, 0, 0], mesh(2)), ([1, 0, 0], mesh(3))]);
    h.publish(older);
    h.publish(newer);
    let p = h.take(1, 0).unwrap();
    assert_eq!(p.plane(PLANE_ROOF), Some(&[9u8][..]), "the absorbed packet's plane was lost");
    assert_eq!(p.shape, CoreShape::Bricks(vec![0, 1]));
    let meshes: Vec<_> = p.meshes().iter().map(|(c, m)| (*c, m.positions[0][0] as usize)).collect();
    assert_eq!(meshes, vec![([0, 0, 0], 2), ([1, 0, 0], 3)], "per chunk the newest mesh, none lost");

    let mut older = packet(1, &world([2, 3]), Some(&[0]));
    older.set_shape(CoreShape::Bricks(vec![0]), vec![([0, 0, 0], mesh(4))]);
    let mut newer = packet(1, &world([2, 3]), None);
    newer.set_shape(CoreShape::Whole, Vec::new());
    h.publish(older);
    h.publish(newer);
    let p = h.take(1, 2).expect("the merged packet on base 2 (packet 2 adopted)");
    assert_eq!(p.shape, CoreShape::Whole);
    assert!(p.meshes().is_empty(), "meshes kept beside a whole reclass");
}

/// The cell boxes of bricks, clipped at the world's edges (a 12 × 8 × 8 world: brick 1 is
/// x 8..12).
#[test]
fn brick_boxes_are_clipped_at_the_edges() {
    assert_eq!(brick_boxes(&[0, 1], 12, 8, 8), vec![([0, 0, 0], [8, 8, 8]), ([8, 0, 0], [4, 8, 8])]);
}

// --- RB-UNTANGLE-2 (Astra's review of the split) ---------------------------------------------

use cubarium_gpu::wgpu_backend::mesh_core::WholeMeshes;
use cubarium_gpu::wgpu_backend::mesh_core::mesher::{ChunkMesh, Solid};

/// A chunk mesh of `quads` quads whose first corner is `tag` (to tell meshes apart).
fn quads(tag: usize, quads: usize) -> ChunkMesh {
    ChunkMesh { positions: vec![[tag as f32; 3]; 4 * quads], ..ChunkMesh::default() }
}

fn tag_of(m: &ChunkMesh) -> usize {
    m.positions[0][0] as usize
}

fn whole(tag: usize) -> WholeMeshes {
    WholeMeshes { classes: Solid::new([16, 8, 8]), meshes: vec![([0, 0, 0], quads(tag, 1))] }
}

/// **P1.2: a packet taken while a newer is published goes back and is handed out first.** The
/// presenter (at base 0) takes packet 1 (brick 0 of world (2, 1)); packet 2 (brick 1 of (2, 3),
/// base 1) is published while it holds it; it cannot stage and gives packet 1 back. It is
/// handed packet 1 again (its own base), never packet 2 first; adopted, then packet 2 onto
/// base 1; the texels are (2, 3). Then the same with a third publication before the presenter
/// comes back: packet 3 (brick 0 of (4, 3)) absorbs both the waiting packet 2 and the one given
/// back, and lands on base 0 carrying all three. Rejects a give-back lost behind a newer
/// packet, a packet handed out on the wrong base, or an update lost in the merge.
#[test]
fn a_packet_taken_while_a_newer_is_published_goes_back_and_comes_first() {
    let h = Handover::default();
    h.reset(1, DIMS);
    let front = world([1, 1]);
    h.publish(packet(1, &world([2, 1]), Some(&[0])));
    let p1 = h.take(1, 0).unwrap();
    h.publish(packet(1, &world([2, 3]), Some(&[1])));
    h.give_back(p1);
    let p1 = h.take(1, 0).expect("the packet given back, on the presenter's base");
    assert_eq!((p1.seq, p1.base), (1, 0));
    let front = applied(&front, &p1);
    let p2 = h.take(1, 1).expect("then the newer one, on the given-back one's seq");
    assert_eq!((p2.seq, p2.base), (2, 1));
    assert!(applied(&front, &p2) == world([2, 3]));

    let h = Handover::default();
    h.reset(1, DIMS);
    h.publish(packet(1, &world([2, 1]), Some(&[0])));
    let p1 = h.take(1, 0).unwrap();
    h.publish(packet(1, &world([2, 3]), Some(&[1])));
    h.give_back(p1);
    h.publish(packet(1, &world([4, 3]), Some(&[0])));
    let p = h.take(1, 0).expect("the third packet, absorbing both, on base 0");
    assert_eq!((p.seq, p.base, p.absorbed), (3, 0, 2));
    assert!(!h.waiting(), "a packet was left behind the merge");
    assert!(applied(&world([1, 1]), &p) == world([4, 3]), "an absorbed brick was lost");
}

/// **P1.2: a publication merges with the slot's lock free.** Packet 1 waits; packet 2's
/// publication takes it out (the claim) and, before the merged packet is put back, the slot's
/// lock is free (`try_lock` succeeds) and the presenter's take returns at once, with nothing
/// to hand out (it is never handed half a merge). Put back, packet 2 carries both on base 0.
/// Rejects absorption under the shared lock, or a packet visible mid-merge.
#[test]
fn a_publication_merges_with_the_slot_free() {
    let h = Handover::default();
    h.reset(1, DIMS);
    h.publish(packet(1, &world([2, 1]), Some(&[0])));
    let claim = h.claim(packet(1, &world([2, 3]), Some(&[1]))).expect("a packet of the slot's world");
    assert!(h.slot.try_lock().is_ok(), "the slot's lock is held while the publication merges");
    assert!(h.take(1, 0).is_none(), "the presenter was handed something mid-merge");
    h.place(claim.merged());
    let p = h.take(1, 0).expect("the merged packet");
    assert_eq!((p.seq, p.base), (2, 0));
    assert!(applied(&world([1, 1]), &p) == world([2, 3]));
}

/// **P1.2: a reset drops an old world's publication and return in flight.** World 1's packet 1
/// is held by the presenter and packet 2 is mid-publication (claimed) when world 2 is
/// installed. The claim's merged packet is dropped when put back, the held packet is dropped
/// when given back, and world 2's first packet is numbered 1 on base 0 and handed to a
/// presenter of world 2 holding 0. Rejects an old world's packet reaching the new world's
/// presenter, or the new world's numbering carried on from the old.
#[test]
fn a_reset_drops_an_old_worlds_publication_and_return_in_flight() {
    let h = Handover::default();
    h.reset(1, DIMS);
    h.publish(packet(1, &world([2, 1]), Some(&[0])));
    let held = h.take(1, 0).unwrap();
    let claim = h.claim(packet(1, &world([2, 3]), Some(&[1]))).unwrap();
    h.reset(2, DIMS);
    h.place(claim.merged());
    h.give_back(held);
    assert!(!h.waiting(), "an old world's packet waits in the new world's slot");
    assert!(h.take(1, 0).is_none() && h.take(2, 0).is_none() && h.take(2, 1).is_none());
    h.publish(packet(2, &world([5, 5]), None));
    let p = h.take(2, 0).expect("the new world's first packet");
    assert_eq!((p.seq, p.base), (1, 0));
}

/// **Adopted packets go back to the pack thread to be freed, a bounded queue.** Six recycled
/// with no pack draining: the pack thread is handed the newest [`MAX_SPENT`] (the older
/// freed by the presenter), then nothing. Rejects an unbounded queue while the pack is idle.
#[test]
fn spent_packets_queue_for_the_pack_thread_bounded() {
    let h = Handover::default();
    h.reset(1, DIMS);
    for k in 0..6u64 {
        let mut p = packet(1, &world([1, 1]), Some(&[0]));
        p.tick = k;
        h.recycle(p);
    }
    let spent: Vec<u64> = h.take_spent().iter().map(|p| p.tick).collect();
    assert_eq!(spent, vec![2, 3, 4, 5]);
    assert!(h.take_spent().is_empty());
}

/// **P2.4: meshes waiting for the free camera stay bounded** (fixed view, then free). A core
/// with meshes; 1000 packets each move the classes of brick k % 2 and remesh chunk k % 5 (5
/// quads): one mesh per chunk waits, the newest (tagged k), the bricks once each, 25 quads.
/// Then chunk meshes past [`PENDING_QUADS`] arrive: everything waiting is dropped and whole
/// meshes are owed; newer chunk meshes are dropped too while owed (the whole supersedes them);
/// whole meshes arriving clear the debt. Rejects meshes, boxes or quads growing with the
/// packets adopted.
#[test]
fn pending_meshes_stay_bounded_while_the_free_camera_is_away() {
    let mut pending = PendingMeshes::default();
    for k in 0..1000usize {
        pending.merge(&CoreShape::Bricks(vec![(k % 2) as u32]), None, vec![([(k % 5) as u32, 0, 0], quads(k, 5))], true);
    }
    assert_eq!(pending.waiting(), (5, 25), "one mesh per chunk, quads counted once");
    let b = pending.batch(u64::MAX, DIMS, false);
    let tags: Vec<_> = b.meshes.iter().map(|(c, m)| (c[0], tag_of(m))).collect();
    assert_eq!(tags, vec![(0, 995), (1, 996), (2, 997), (3, 998), (4, 999)], "the newest per chunk, in arrival order");
    assert_eq!(b.boxes, brick_boxes(&[0, 1], 16, 8, 8), "each brick once");

    let per = (PENDING_QUADS / 64 + 1) as usize;
    for k in 0..64u32 {
        pending.merge(&CoreShape::Nothing, None, vec![([k, 1, 0], quads(1, per))], true);
    }
    assert!(pending.owed && pending.is_empty(), "past the cap: dropped, whole meshes owed");
    pending.merge(&CoreShape::Bricks(vec![0]), None, vec![([0, 0, 0], quads(7, 1))], true);
    assert!(pending.is_empty(), "chunk meshes kept while whole meshes are owed");
    pending.merge(&CoreShape::Nothing, Some(Box::new(whole(9))), Vec::new(), true);
    assert!(!pending.owed && !pending.asked);
    let b = pending.batch(u64::MAX, DIMS, false);
    assert!(b.whole.is_some(), "the whole meshes");
}

/// **No core meshes, nothing waits; a full pack without meshes owes them.** Meshes adopted
/// while the core has none are dropped (its first build classes the texels). A full pack
/// (shape whole) with no whole meshes (made while the core had none) drops what waits and
/// owes whole meshes. Rejects meshes kept for no core, or a full pack leaving stale meshes.
#[test]
fn without_core_meshes_nothing_waits_and_a_bare_full_pack_owes_whole_meshes() {
    let mut pending = PendingMeshes::default();
    pending.merge(&CoreShape::Bricks(vec![0]), None, vec![([0, 0, 0], quads(1, 3))], false);
    assert!(pending.is_empty() && !pending.owed);
    pending.merge(&CoreShape::Bricks(vec![0]), None, vec![([0, 0, 0], quads(1, 3))], true);
    pending.merge(&CoreShape::Whole, None, Vec::new(), true);
    assert!(pending.is_empty() && pending.owed, "a full pack without meshes left the old ones waiting");
}

/// **P1.3: a frame installs a bounded share** (RB-UNTANGLE-3: of whole groups). Four chunk
/// meshes of 10 quads, on chunks three apart (no two touch: four groups), wait; a budget of
/// 25 hands over the first two groups, then the next two, then nothing; a group over the
/// budget by itself is handed over alone to be staged (a frame always makes progress, and
/// the group is still shown at once); whole meshes go alone in their frame, the chunk meshes
/// after them the next frame; nothing at all while the core is still staging. Rejects a frame
/// installing everything, none, out of order, or a group split across frames.
#[test]
fn a_frame_installs_a_bounded_share_in_order() {
    let mut pending = PendingMeshes::default();
    let four: Vec<_> = (0..4u32).map(|k| ([3 * k, 0, 0], quads(k as usize, 10))).collect();
    pending.merge(&CoreShape::Nothing, None, four, true);
    let take = |p: &mut PendingMeshes, budget| p.batch(budget, DIMS, false).meshes.iter().map(|(c, _)| c[0]).collect::<Vec<_>>();
    assert_eq!(take(&mut pending, 25), vec![0, 3]);
    assert_eq!(pending.waiting(), (2, 20));
    assert_eq!(take(&mut pending, 25), vec![6, 9]);
    assert!(take(&mut pending, 25).is_empty());
    pending.merge(&CoreShape::Nothing, None, vec![([15, 0, 0], quads(5, 40)), ([18, 0, 0], quads(6, 1))], true);
    assert!(pending.batch(25, DIMS, true).is_empty(), "work handed over while the core stages");
    let b = pending.batch(25, DIMS, false);
    assert!(b.meshes.is_empty(), "the big group shown beside others");
    assert_eq!(b.staged.as_ref().map(|g| g.iter().map(|(c, _)| c[0]).collect::<Vec<_>>()), Some(vec![15]), "the big group alone, staged");
    assert_eq!(take(&mut pending, 25), vec![18]);
    pending.merge(&CoreShape::Nothing, Some(Box::new(whole(1))), Vec::new(), true);
    pending.merge(&CoreShape::Nothing, None, vec![([21, 0, 0], quads(7, 1))], true);
    let b = pending.batch(25, DIMS, false);
    assert!(b.whole.is_some() && b.meshes.is_empty(), "the whole alone in its frame");
    assert_eq!(take(&mut pending, 25), vec![21], "the chunk meshes made after it, next");
}

/// **P2.4 and whole meshes through absorption.** An older packet's whole meshes survive a
/// newer one's chunk meshes (both kept: the whole installs first); a newer whole supersedes
/// an older's chunk meshes; a newer full pack without meshes drops an older whole (stale).
/// Plane notes: 10 + 10 are kept, 40 + 40 (past [`MAX_NOTES`]) dropped (those planes copy
/// whole). Rejects a lost or stale whole, or notes growing without bound.
#[test]
fn whole_meshes_and_notes_through_absorption() {
    let h = Handover::default();
    h.reset(1, DIMS);
    let mut older = packet(1, &world([1, 1]), Some(&[0]));
    older.set_whole(whole(4));
    let mut newer = packet(1, &world([1, 1]), Some(&[1]));
    newer.set_shape(CoreShape::Bricks(vec![1]), vec![([1, 0, 0], quads(5, 1))]);
    h.publish(older);
    h.publish(newer);
    let p = h.take(1, 0).unwrap();
    assert_eq!(p.whole().map(|w| tag_of(&w.meshes[0].1)), Some(4), "the older whole was lost");
    assert_eq!(p.meshes().len(), 1, "the newer chunk mesh was lost");

    let mut older = packet(1, &world([1, 1]), Some(&[0]));
    older.set_shape(CoreShape::Bricks(vec![0]), vec![([0, 0, 0], quads(6, 1))]);
    let mut newer = packet(1, &world([1, 1]), Some(&[1]));
    newer.set_whole(whole(7));
    h.publish(older);
    h.publish(newer);
    let p = h.take(1, 2).unwrap();
    assert!(p.meshes().is_empty() && p.whole().is_some(), "an older chunk mesh kept beside a newer whole");

    let mut older = packet(1, &world([1, 1]), Some(&[0]));
    older.set_whole(whole(8));
    let mut newer = packet(1, &world([1, 1]), None);
    newer.set_shape(CoreShape::Whole, Vec::new());
    h.publish(older);
    h.publish(newer);
    let p = h.take(1, 4).unwrap();
    assert!(p.whole().is_none() && p.shape == CoreShape::Whole, "a whole older than a full pack survived it");

    for (n, kept) in [(10, 20), (40, 0)] {
        let mut older = packet(1, &world([1, 1]), Some(&[0]));
        older.set_notes(n);
        let mut newer = packet(1, &world([1, 1]), Some(&[0]));
        newer.set_notes(n);
        newer.absorb(*older, DIMS);
        assert_eq!(newer.notes(), kept, "{n} + {n} notes");
    }
}

/// **P2.7: the pack prepares again while either light is unfinished.** A packet whose sky
/// plane is in, while the presenter's light shafts still bake: unfinished (the pack thread
/// keeps preparing, so the shafts are shown when they land, paused or not); the sky plane
/// pending alone: unfinished; both in: finished. Rejects a retry that tracks the sky alone.
#[test]
fn the_light_is_unfinished_while_either_part_bakes() {
    let mut p = packet(1, &world([1, 1]), Some(&[0]));
    let shafts = PrepCtx { sunvis_pending: true, ..PrepCtx::default() };
    assert!(light_unfinished(&p, &shafts));
    assert!(!light_unfinished(&p, &PrepCtx::default()));
    p.feed.light_pending = true;
    assert!(light_unfinished(&p, &PrepCtx::default()));
}

/// **P2.5 / P2.6: a plant pick's stand reaches its own pick, never another.** The presenter
/// publishes pick serial 5 of world 1 (no stand) and then asks; the pack thread answers and the
/// pick gets the stand in its cell. With nothing asked, no answer is given. Two probes of one
/// frame (the same frame tag 9) publish picks 6 and then 7 (a sky pick): pick 6's question
/// answered after 7 replaced it lands nowhere, nor does an answer asked in another world.
/// Rejects an answer lost because the question raced the pick, or one written into a newer
/// pick of the same frame or another world's.
#[test]
fn a_plant_picks_stand_reaches_its_pick() {
    let ask = StandAsk::default();
    // (serial, frame tag, stand), and the world shown.
    let slot = Mutex::new(None::<(u64, u64, Option<u64>)>);
    let world = 1u64;
    let stands = |cell: [u32; 3]| Some(u64::from(cell[0]) * 100);
    let put = |serial: u64, generation: u64, stand: Option<u64>| {
        let mut s = slot.lock().unwrap();
        if let Some(p) = s.as_mut().filter(|p| p.0 == serial && generation == world) {
            p.2 = stand;
        }
    };
    assert!(!ask.answer(world, stands, put), "an answer with nothing asked");
    *slot.lock().unwrap() = Some((5, 9, None));
    ask.ask(5, world, [3, 0, 0]);
    assert!(ask.waiting());
    assert!(ask.answer(world, stands, put));
    assert_eq!(*slot.lock().unwrap(), Some((5, 9, Some(300))));
    *slot.lock().unwrap() = Some((6, 9, None));
    ask.ask(6, world, [4, 0, 0]);
    *slot.lock().unwrap() = Some((7, 9, None));
    ask.answer(world, stands, put);
    assert_eq!(*slot.lock().unwrap(), Some((7, 9, None)), "pick 6's answer landed in pick 7 of the same frame");
    ask.ask(7, world + 1, [4, 0, 0]);
    ask.answer(world, stands, put);
    assert_eq!(*slot.lock().unwrap(), Some((7, 9, None)), "another world's answer landed");
    // RB-UNTANGLE-4: the old world's side left the newer world's question for its own side.
    assert!(ask.waiting(), "the old world's side consumed the new world's question");
}
