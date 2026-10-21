//! SKY-PLANES-TESTS: independent checks of the changed-only slow-plane uploads
//! ([`SlowPlanes::note`], [`SlowPlanes::pack_regions`], [`SlowPlanes::upload_regions`],
//! [`PlaneBox::diff`], [`PlaneBox::copy`]).
//!
//! Contract (the brief's intent, not the code): after any sequence of plane changes every
//! staging buffer and the images equal the latest plane once a pack (an upload) has taken it;
//! a buffer or images whose history is missing (a skipped version, a new world, forgotten
//! images) takes the whole plane; boxes never reach outside the plane. A box may be larger than
//! the change, never smaller.
//!
//! Oracles: the plane contents themselves (a model holding each buffer's and the images' bytes,
//! moved only by the boxes the planes hand out, or whole where they hand out none), and
//! hand-worked boxes for a single changed byte at the plane's first and last cell. CPU only.
#![forbid(unsafe_code)]

use super::*;

/// A tiny plane: odd sizes, so a row, a slab and the plane are no power of two.
const W: u32 = 7;
const H: u32 = 5;
const D: u32 = 4;
const N: usize = (W * H * D) as usize;

fn at(x: u32, y: u32, z: u32) -> usize {
    ((z * H + y) * W + x) as usize
}

/// xorshift64: the model's moves, seeded per run (the seed is in every failure message).
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn inside(b: &PlaneBox) -> bool {
    b.x0 < b.x1 && b.y0 < b.y1 && b.z0 < b.z1 && b.x1 <= W && b.y1 <= H && b.z1 <= D
}

/// `old` with `boxes` copied in from `new`.
fn applied(old: &[u8], new: &[u8], boxes: &[PlaneBox]) -> Vec<u8> {
    let mut out = old.to_vec();
    for b in boxes {
        b.copy(W, H, &mut out, new);
    }
    out
}

/// **A single changed byte at the plane's last cell, or its first, is boxed as exactly that
/// byte.** (6, 4, 3) is the far corner of the 7 x 5 x 4 plane: x1 = 7, y1 = 5, z1 = 4 are the
/// plane's own ends. Rejects a far edge off by one (the byte left out, or a box past the plane)
/// and a diff that boxes whole rows or slabs where one byte moved.
#[test]
fn a_single_changed_byte_is_boxed_as_exactly_that_byte_at_either_corner() {
    let old = vec![10u8; N];
    for (x, y, z) in [(W - 1, H - 1, D - 1), (0, 0, 0), (W - 1, 0, 0), (0, H - 1, D - 1)] {
        let mut new = old.clone();
        new[at(x, y, z)] = 11;
        let boxes = PlaneBox::diff(W, H, &old, &new);
        assert_eq!(
            boxes,
            vec![PlaneBox { x0: x, x1: x + 1, y0: y, y1: y + 1, z0: z, z1: z + 1 }],
            "one byte at ({x}, {y}, {z})"
        );
        assert_eq!(applied(&old, &new, &boxes), new);
    }
}

/// **The diff's boxes cover every moved byte, stay inside the plane and leave unchanged slabs
/// alone, for touching changes, the top row, both z edges and a whole-plane change.** Cases
/// worked by hand: two changes in neighbouring slabs at the same rows and columns (touching
/// boxes); changes at x 0 and x 6 of one row (a span the whole width); the top row of the last
/// slab; slab 0 and slab 3 only (both z edges, nothing between); every byte moved. Rejects a
/// box that drops a byte at an edge, one past the plane, and one over an unchanged slab.
#[test]
fn diff_boxes_cover_touching_edge_and_whole_plane_changes_and_nothing_outside() {
    let old: Vec<u8> = (0..N).map(|i| (i * 37 % 251) as u8).collect();
    let cases: Vec<(&str, Vec<(u32, u32, u32)>)> = vec![
        ("touching slabs", vec![(2, 1, 1), (3, 2, 1), (2, 1, 2), (3, 2, 2)]),
        ("one row's both ends", vec![(0, 3, 1), (W - 1, 3, 1)]),
        ("top row, last slab", (0..W).map(|x| (x, H - 1, D - 1)).collect()),
        ("both z edges only", vec![(4, 2, 0), (1, 0, D - 1)]),
        ("whole plane", (0..D).flat_map(|z| (0..H).flat_map(move |y| (0..W).map(move |x| (x, y, z)))).collect()),
    ];
    for (what, cells) in cases {
        let mut new = old.clone();
        for &(x, y, z) in &cells {
            new[at(x, y, z)] ^= 0xA5;
        }
        let boxes = PlaneBox::diff(W, H, &old, &new);
        assert!(!boxes.is_empty(), "{what}: no boxes for a change");
        for b in &boxes {
            assert!(inside(b), "{what}: {b:?} is not inside the {W}x{H}x{D} plane");
            for z in b.z0..b.z1 {
                assert!(cells.iter().any(|c| c.2 == z), "{what}: {b:?} covers slab {z}, which did not change");
            }
        }
        assert_eq!(applied(&old, &new, &boxes), new, "{what}: the boxes leave a moved byte out");
        let texels: usize = boxes.iter().map(PlaneBox::texels).sum();
        assert!(texels <= N, "{what}: {texels} texels boxed in a plane of {N}");
        if what == "whole plane" {
            assert_eq!(texels, N, "a whole-plane change boxes the whole plane once");
        }
    }
    assert!(PlaneBox::diff(W, H, &old, &old).is_empty(), "no change, no boxes");
}

/// **A box at the plane's far edges copies exactly its own bytes.** Box x 4..7, y 3..5, z 2..4
/// (it ends at all three of the plane's far edges), copied from a plane of 1s into one of 0s:
/// every byte inside is 1, every byte outside 0. Rejects a copy past a row's or a slab's end and
/// one that leaves the box's last row or slab out.
#[test]
fn a_box_at_the_far_edges_copies_only_its_own_bytes() {
    let b = PlaneBox { x0: 4, x1: W, y0: 3, y1: H, z0: 2, z1: D };
    let src = vec![1u8; N];
    let mut dst = vec![0u8; N];
    b.copy(W, H, &mut dst, &src);
    for z in 0..D {
        for y in 0..H {
            for x in 0..W {
                let want = u8::from((4..W).contains(&x) && (3..H).contains(&y) && (2..D).contains(&z));
                assert_eq!(dst[at(x, y, z)], want, "byte ({x}, {y}, {z})");
            }
        }
    }
    assert_eq!(b.texels(), 3 * 2 * 2);
}

fn keys(roof: u64, sky: u64) -> [u64; SLOW_PLANES] {
    let mut k = [3; SLOW_PLANES];
    k[PLANE_ROOF] = roof;
    k[PLANE_SKY] = sky;
    k
}

/// **A buffer behind a version nobody noted, or behind a new world, takes the whole plane.**
/// Buffers 0 and 1 and the images hold world A's sky at key 1. Then:
/// - A's change to key 2 is noted, key 3 is reached unnoted (a skipped version), key 3 to 4 is
///   noted: a buffer at 1 must take key 4 whole, and so must the images (they hold 2).
/// - World B's sky at key 5 arrives unnoted, then B's own edit 5 to 6 is noted: buffer 1 (still
///   at 1) and the images (at 4) take key 6 whole, not just B's edit.
/// A buffer exactly one noted change behind takes only that change's boxes (not vacuous).
/// Rejects a history check that chains across a gap (the buffer keeps A's terrain under B's).
#[test]
fn a_buffer_behind_a_skipped_version_or_a_new_world_takes_the_whole_plane() {
    let one = |x| vec![PlaneBox { x0: x, x1: x + 1, y0: 0, y1: 1, z0: 0, z1: 1 }];
    let mut slow = SlowPlanes::new(2);
    slow.pack(0, keys(1, 1));
    slow.pack(1, keys(1, 1));
    slow.upload(0);
    slow.note(PLANE_SKY, 1, 2, one(1));
    let (w, r) = slow.pack_regions(0, keys(1, 2));
    assert!(w[PLANE_SKY] && r[PLANE_SKY] == Some(one(1)), "one noted change behind: its boxes ({r:?})");
    assert_eq!(slow.upload_regions(0).1[PLANE_SKY], Some(one(1)));
    // Key 3 unnoted, then 3 -> 4 noted.
    slow.note(PLANE_SKY, 3, 4, one(4));
    let (w, r) = slow.pack_regions(1, keys(1, 4));
    assert!(w[PLANE_SKY] && r[PLANE_SKY].is_none(), "buffer 1 at key 1, key 3 never noted: whole, got {r:?}");
    let (w, r) = slow.pack_regions(0, keys(1, 4));
    assert!(w[PLANE_SKY] && r[PLANE_SKY].is_none(), "buffer 0 at key 2, key 3 never noted: whole, got {r:?}");
    let (c, r) = slow.upload_regions(0);
    assert!(c[PLANE_SKY] && r[PLANE_SKY].is_none(), "the images at key 2: whole, got {r:?}");
    // World B: key 5 unnoted, its edit 5 -> 6 noted.
    slow.pack(1, keys(1, 1));
    slow.note(PLANE_SKY, 5, 6, one(6));
    let (w, r) = slow.pack_regions(1, keys(1, 6));
    assert!(w[PLANE_SKY] && r[PLANE_SKY].is_none(), "a buffer holding world A takes world B whole, got {r:?}");
    let (c, r) = slow.upload_regions(1);
    assert!(c[PLANE_SKY] && r[PLANE_SKY].is_none(), "the images holding world A take world B whole, got {r:?}");
    // The roof never moved: never written, never uploaded.
    assert!(!slow.pack_regions(0, keys(1, 6)).0[PLANE_ROOF]);
}

/// Each staging buffer's and the images' bytes of the roof and the sky, moved only as the slow
/// planes say.
struct Model {
    slow: SlowPlanes,
    truth: [Vec<u8>; 2],
    keys: [u64; 2],
    buffers: Vec<[Vec<u8>; 2]>,
    images: [Vec<u8>; 2],
    /// Packs and uploads of a plane that moved: by boxes smaller than the plane, and whole.
    by_boxes: usize,
    whole: usize,
}

const PLANES: [usize; 2] = [PLANE_ROOF, PLANE_SKY];

impl Model {
    fn new(buffers: usize) -> Model {
        let junk = |b: u8| [vec![b; N], vec![b ^ 0x0F; N]];
        Model {
            slow: SlowPlanes::new(buffers),
            truth: [vec![0; N], vec![255; N]],
            keys: [0, 0],
            buffers: (0..buffers).map(|b| junk(100 + b as u8)).collect(),
            images: junk(200),
            by_boxes: 0,
            whole: 0,
        }
    }

    fn slow_keys(&self) -> [u64; SLOW_PLANES] {
        keys(self.keys[0], self.keys[1])
    }

    /// Plane `j` moves to `new` under the next key; noted with its diff's boxes or not.
    fn change(&mut self, j: usize, new: Vec<u8>, noted: bool) {
        if noted {
            let boxes = PlaneBox::diff(W, H, &self.truth[j], &new);
            self.slow.note(PLANES[j], self.keys[j], self.keys[j] + 1, boxes);
        }
        self.keys[j] += 1;
        self.truth[j] = new;
    }

    fn take(&mut self, boxes: &Option<Vec<PlaneBox>>, dst: &mut Vec<u8>, src: &[u8], what: &str) {
        match boxes {
            Some(list) => {
                for b in list {
                    assert!(inside(b), "{what}: {b:?} outside the plane");
                    b.copy(W, H, dst, src);
                }
                if list.iter().map(PlaneBox::texels).sum::<usize>() < N {
                    self.by_boxes += 1;
                }
            }
            None => {
                dst.copy_from_slice(src);
                self.whole += 1;
            }
        }
    }

    fn pack(&mut self, b: usize, what: &str) {
        let (write, regions) = self.slow.pack_regions(b, self.slow_keys());
        for (j, &p) in PLANES.iter().enumerate() {
            let mut buf = std::mem::take(&mut self.buffers[b][j]);
            if write[p] {
                let src = self.truth[j].clone();
                self.take(&regions[p], &mut buf, &src, what);
            }
            assert!(buf == self.truth[j], "{what}: buffer {b}'s plane {p} is not the latest after a pack (wrote {})", write[p]);
            self.buffers[b][j] = buf;
        }
    }

    /// A frame uploads from `b`; `runs` false: it is displaced before it runs (nothing copied,
    /// the images forgotten).
    fn upload(&mut self, b: usize, runs: bool, what: &str) {
        let (copy, regions) = self.slow.upload_regions(b);
        if !runs {
            self.slow.forget_images();
            return;
        }
        for (j, &p) in PLANES.iter().enumerate() {
            let mut img = std::mem::take(&mut self.images[j]);
            if copy[p] {
                let src = self.buffers[b][j].clone();
                self.take(&regions[p], &mut img, &src, what);
            }
            assert!(img == self.buffers[b][j], "{what}: the images' plane {p} is not buffer {b}'s after an upload (copied {})", copy[p]);
            self.images[j] = img;
        }
    }
}

/// **After any sequence of plane changes, every buffer a pack writes and the images an upload
/// fills hold the latest plane.** A bounded random walk (6 seeds x 400 moves, a 7 x 5 x 4 plane,
/// 2 and 3 staging buffers): changes of the roof or the sky (one byte anywhere incl. the edges,
/// a box at the far edges, the top row, a whole plane), noted with their diff or not (a skipped
/// version), a new world (every byte new, unnoted), packs into the ring's next buffer or a
/// random one (a buffer left behind for many changes), uploads, uploads skipped, and displaced
/// frames (the upload taken, never run, the images forgotten). The model's bytes move only by
/// the boxes handed out (or whole where none are). Not vacuous: some packs and uploads must move
/// by boxes smaller than the plane, and some go whole. Rejects a stale buffer or image after a
/// gap in the notes, an evicted note, a forgotten image or a missed box edge.
#[test]
fn every_buffer_and_the_images_hold_the_latest_plane_after_any_sequence() {
    for seed in 1..=6u64 {
        for buffers in [2usize, 3] {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
            let mut m = Model::new(buffers);
            let mut ring = 0usize;
            for step in 0..400 {
                let what = format!("seed {seed}, {buffers} buffers, step {step}");
                let j = rng.below(2) as usize;
                match rng.below(100) {
                    0..=39 => {
                        let mut new = m.truth[j].clone();
                        match rng.below(4) {
                            0 => {
                                let i = rng.below(N as u64) as usize;
                                new[i] = new[i].wrapping_add(1 + rng.below(250) as u8);
                            }
                            1 => {
                                let b = PlaneBox { x0: W - 2, x1: W, y0: H - 1, y1: H, z0: D - 2, z1: D };
                                let fill = rng.next() as u8;
                                b.copy(W, H, &mut new, &vec![fill; N]);
                            }
                            2 => {
                                let z = rng.below(u64::from(D)) as u32;
                                for x in 0..W {
                                    new[at(x, H - 1, z)] ^= 0x3C;
                                }
                            }
                            _ => {
                                for v in new.iter_mut() {
                                    *v = v.wrapping_add(7);
                                }
                            }
                        }
                        let noted = rng.below(10) != 0;
                        m.change(j, new, noted);
                    }
                    40..=42 => {
                        let new = (0..N).map(|_| rng.next() as u8).collect();
                        m.change(j, new, false);
                    }
                    43..=84 => {
                        let b = if rng.below(8) == 0 { rng.below(buffers as u64) as usize } else { ring };
                        ring = (ring + 1) % buffers;
                        m.pack(b, &what);
                        match rng.below(10) {
                            0 => {}
                            1 => m.upload(b, false, &what),
                            _ => m.upload(b, true, &what),
                        }
                    }
                    _ => {
                        // A change of the other plane, noted, at the same moment.
                        let k = 1 - j;
                        let mut new = m.truth[k].clone();
                        let i = rng.below(N as u64) as usize;
                        new[i] ^= 0xFF;
                        m.change(k, new, true);
                    }
                }
            }
            assert!(m.by_boxes > 0 && m.whole > 0, "seed {seed}, {buffers} buffers: by boxes {}, whole {}", m.by_boxes, m.whole);
        }
    }
}
