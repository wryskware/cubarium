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
    older.set_shape(CoreShape::Bricks(vec![0]), brick_boxes(&[0], 16, 8, 8), vec![([0, 0, 0], mesh(1))]);
    let mut newer = packet(1, &world([2, 3]), Some(&[1]));
    newer.set_shape(CoreShape::Bricks(vec![1]), brick_boxes(&[1], 16, 8, 8), vec![([0, 0, 0], mesh(2)), ([1, 0, 0], mesh(3))]);
    h.publish(older);
    h.publish(newer);
    let p = h.take(1, 0).unwrap();
    assert_eq!(p.plane(PLANE_ROOF), Some(&[9u8][..]), "the absorbed packet's plane was lost");
    assert_eq!(p.shape, CoreShape::Bricks(vec![0, 1]));
    let meshes: Vec<_> = p.meshes().iter().map(|(c, m)| (*c, m.positions[0][0] as usize)).collect();
    assert_eq!(meshes, vec![([0, 0, 0], 2), ([1, 0, 0], 3)], "per chunk the newest mesh, none lost");

    let mut older = packet(1, &world([2, 3]), Some(&[0]));
    older.set_shape(CoreShape::Bricks(vec![0]), brick_boxes(&[0], 16, 8, 8), vec![([0, 0, 0], mesh(4))]);
    let mut newer = packet(1, &world([2, 3]), None);
    newer.set_shape(CoreShape::Whole, Vec::new(), Vec::new());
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
