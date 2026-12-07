//! **PATCH-FOLLOW, the independent pass on the cover's report**: during a spread step the
//! cover lists the slots a reshape moved, and a reader that takes the list only now and then
//! must lose nothing. The contract a reader relies on: between two reads, every slot whose
//! face or bloom (as [`Cover::bloom_of`] answers for the face in it) differs from the last
//! read, a slot emptied by the swap included, is in the lists taken since (repeats and extra
//! slots allowed), and [`Cover::reshapes_listed_since`] says so; a reshape made while no step
//! is slicing is not listed, and the stamp says that too.
//!
//! The reference is the cover's own public answer before and after (slot by slot), never the
//! tracked changes. Small fixed patches of faces, a fixed generator, three bloom shapes.

use super::*;
use crate::BloomShape;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

/// What a reader sees in each slot: the face and its bloom.
fn seen(cover: &Cover) -> Vec<(Face, Face)> {
    (0..cover.face_count()).map(|s| {
        let f = cover.in_slot(s).unwrap().face;
        (f, cover.bloom_of(f))
    }).collect()
}

fn flower(face: Face) -> CoveredFace {
    CoveredFace { face, owner: 1, leafiness: 1.0, rooted: false, spur: SpurPhase::Flower, spur_timer_s: 0.0, visits: 0, nectar: 1.0, fruit: 0.0 }
}

/// The candidate faces: a 6 x 6 patch on one wall (one or several bloom cells, by the root),
/// and a short run facing another way.
fn candidates() -> Vec<Face> {
    let mut out: Vec<Face> = (0..6).flat_map(|y| (0..6).map(move |z| Face::new(3, y, z, FaceDir::NegX))).collect();
    out.extend((0..4).map(|x| Face::new(x, 2, 5, FaceDir::PosZ)));
    out
}

/// **Every slot a reshape moved reaches a reader that reads only now and then**: random covers
/// and clearings (a middle slot, the first, the last itself), read after every edit and after
/// 2, 5 and 13 edits, under blooms off, small blooms over small cells, and one big cell cut
/// into pairs.
#[test]
fn a_reader_of_the_listed_slots_misses_no_moved_slot_however_rarely_it_reads() {
    let wrap = cubarium_voxel::Wrap { width: 8, depth: 8, wrap_z: true };
    let slices = crate::spread::SliceMap::new(2, 0, wrap);
    let all = candidates();
    let (mut renamed_reads, mut first_moved_reads, mut tail_reads) = (0, 0, 0);
    for shape in [BloomShape::OFF, BloomShape { target: 2.0, root: 4, bunch: 0 }, BloomShape { target: 1.5, root: 8, bunch: 0 }] {
        for every in [1u32, 2, 5, 13] {
            let mut rng = Rng(u64::from(every) * 31 + (shape.target * 10.0) as u64);
            let mut cover = Cover::default();
            cover.ensure_built(shape);
            cover.slice_by(&slices);
            let mut before = seen(&cover);
            let mut stamp = cover.reshapes();
            let mut taken: Vec<u32> = Vec::new();
            for edit in 0..400u32 {
                let n = cover.face_count();
                let free: Vec<Face> = all.iter().copied().filter(|f| cover.rt.index.get(f).is_none()).collect();
                if n < 4 || (!free.is_empty() && rng.below(100) < 52) {
                    cover.add_face(flower(free[rng.below(free.len() as u64) as usize]), 0, None);
                } else {
                    let slot = match rng.below(8) {
                        0 | 1 => n - 1,
                        2 => 0,
                        _ => rng.below(n as u64) as usize,
                    };
                    tail_reads += usize::from(slot == n - 1);
                    let _ = cover.remove_slot(slot);
                }
                // The step's list is taken after each edit (as a spread step's end does) and
                // kept until the reader reads.
                taken.extend(cover.take_listed());
                if edit % every != every - 1 {
                    continue;
                }
                let what = format!("shape {shape:?} read every {every}, edit {edit}");
                assert!(cover.reshapes_listed_since(stamp), "{what}: the reshapes since the last read said unlisted");
                let now = seen(&cover);
                let moved: Vec<u32> = (0..before.len().max(now.len())).filter(|&i| before.get(i) != now.get(i)).map(|i| i as u32).collect();
                let missed: Vec<u32> = moved.iter().copied().filter(|s| !taken.contains(s)).collect();
                assert!(missed.is_empty(), "{what}: slots moved but not listed {missed:?} (moved {moved:?}, listed {taken:?})");
                // Fixture: renames of faces that stayed put (a bloom split or merged), and a
                // group's first slot taken over by another group.
                let stayed = |i: usize| before.get(i).zip(now.get(i)).is_some_and(|(a, b)| a.0 == b.0);
                renamed_reads += usize::from((0..now.len()).any(|i| stayed(i) && before[i].1 != now[i].1));
                let firsts = |v: &[(Face, Face)]| -> std::collections::BTreeMap<Face, usize> {
                    let mut m = std::collections::BTreeMap::new();
                    for (i, &(_, name)) in v.iter().enumerate() {
                        m.entry(name).or_insert(i);
                    }
                    m
                };
                let (fb, fa) = (firsts(&before), firsts(&now));
                first_moved_reads += usize::from(fb.iter().any(|(name, &i)| stayed(i) && fa.get(name) != Some(&i)));
                before = now;
                stamp = cover.reshapes();
                taken.clear();
            }
            // Forbidden: a reshape outside a slicing step passed off as listed.
            cover.unslice();
            if all.iter().all(|f| cover.rt.index.get(f).is_some()) {
                let _ = cover.remove_slot(0);
            }
            let stamp = cover.reshapes();
            cover.add_face(flower(all.iter().copied().find(|f| cover.rt.index.get(f).is_none()).unwrap()), 0, None);
            assert!(!cover.reshapes_listed_since(stamp), "shape {shape:?}: a cover made with no slicing passed as listed");
            cover.slice_by(&slices);
            let stamp = cover.reshapes();
            let _ = cover.remove_slot(0);
            assert!(!cover.reshapes_listed_since(stamp - 1), "shape {shape:?}: an unlisted reshape forgotten by a later listed one");
            assert!(cover.reshapes_listed_since(stamp), "shape {shape:?}: a listed clearing after slicing again");
        }
    }
    assert!(renamed_reads > 20, "fixture: blooms split or merged under faces that stayed ({renamed_reads} reads)");
    assert!(first_moved_reads > 10, "fixture: a bloom's first slot passed to another ({first_moved_reads} reads)");
    assert!(tail_reads > 20, "fixture: the last slot cleared itself ({tail_reads} times)");
}
