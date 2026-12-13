//! FINE-ROWS-TESTS: an independent pass over "settled plant rows kept by a revision; draw order
//! by radix sort". The expectations come from the requirement, not the code:
//! - a kept row is always the row a full rebuild would make: `RevRig::frame` reads every draw's
//!   record back from the device copy and compares it with its full entry, and the test build's
//!   full check panics on a stale row;
//! - the draw order is exactly `sort_unstable`'s (key, then candidate) on the same pairs.
use super::*;
use super::super::super::radix::sort_pairs;

fn fill(i: &mut FineInstance, f: u32) {
    morph_of(i).states[0].fill = [f; 4];
}

fn step_root(i: &mut FineInstance) {
    let FinePlace::Grown { ref mut root, .. } = i.place else { unreachable!() };
    root[1] += 1.;
}

/// Revision 0 ("no revision": every maker but the plant list) beside revised rows: a row
/// without a revision is compared in full every picture, so each change under 0 is made at
/// once, even two pictures running (where the remembered revision is 0 too), and a row that
/// drops its revision as it changes is made again. Its revised neighbour is kept by revision.
/// (made, checked in full, kept by revision) are hand-counted per picture.
#[test]
fn rows_without_a_revision_are_remade_on_every_change_beside_revised_rows() {
    let mut rig = RevRig::new();
    let mut rows = EntryRows::default();
    let t = PlantTiming::default();
    let mut inst = vec![revised(3, 0), revised(7, 40), revised(9, 0)];
    let all = [(0, 0, 0), (1, 0, 0), (2, 0, 0)];
    assert_eq!(rig.frame(&mut rows, &inst, &all, t), (3, 3, 0), "three new rows");
    assert_eq!(rig.frame(&mut rows, &inst, &all, t), (0, 2, 1), "the two without a revision checked in full");
    fill(&mut inst[0], 9);
    assert_eq!(rig.frame(&mut rows, &inst, &all, t), (1, 2, 1), "a change under revision 0");
    fill(&mut inst[0], 10);
    assert_eq!(rig.frame(&mut rows, &inst, &all, t), (1, 2, 1), "a second change under revision 0, the picture after");
    // The revised row drops its revision as it moves: made again, and again on its next move.
    step_root(&mut inst[1]);
    morph_of(&mut inst[1]).rev = 0;
    assert_eq!(rig.frame(&mut rows, &inst, &all, t), (1, 3, 0), "a revision dropped with a move");
    step_root(&mut inst[1]);
    assert_eq!(rig.frame(&mut rows, &inst, &all, t), (1, 3, 0), "moved again under revision 0");
    // A revision given over unchanged inputs: checked once in full and kept, then kept by it.
    morph_of(&mut inst[0]).rev = 50;
    assert_eq!(rig.frame(&mut rows, &inst, &all, t), (0, 3, 0), "a revision given");
    assert_eq!(rig.frame(&mut rows, &inst, &all, t), (0, 2, 1), "kept by its revision");
    // The camera turns: the same draws in the reverse order keep their rows.
    let reversed = [(2, 0, 0), (1, 0, 0), (0, 0, 0)];
    assert_eq!(rig.frame(&mut rows, &inst, &reversed, t), (0, 2, 1), "the draw order reversed");
    fill(&mut inst[2], 11);
    assert_eq!(rig.frame(&mut rows, &inst, &reversed, t), (1, 2, 1), "a change after the reorder");
}

/// At the wrap seam one plant is drawn on two laps at once (the same instance and level
/// twice), under one revision. Both rows must stay right picture after picture, and when the
/// camera's lap list turns round (each draw's lap index names the other lap). A short check
/// that missed the lap would keep one lap's row for the other.
#[test]
fn a_plant_drawn_on_two_laps_at_the_seam_keeps_both_rows_right() {
    let mut rig = RevRig::new();
    let mut rows = EntryRows::default();
    let t = PlantTiming::default();
    let inst = vec![revised(5, 70), revised(6, 71)];
    let seam = [(0, 0, 0), (0, 0, 1), (1, 0, 0)];
    let turned = [(0, 0, 1), (0, 0, 0), (1, 0, 0)];
    // `RevRig::frame` asserts every draw's device record is its full entry.
    for draws in [&seam, &seam, &seam, &turned, &turned, &seam] {
        rig.frame(&mut rows, &inst, draws, t);
    }
    // Off the seam on the far lap only: the one row is made there, then kept by its revision.
    let far = [(0, 0, 1), (1, 0, 0)];
    rig.frame(&mut rows, &inst, &far, t);
    assert_eq!(rig.frame(&mut rows, &inst, &far, t), (0, 0, 2), "settled off the seam");
}

/// The order's reference: the same pairs by `sort_unstable` (a total order: the candidates
/// are distinct).
fn reference(v: &[(u64, u32)]) -> Vec<(u64, u32)> {
    let mut want = v.to_vec();
    want.sort_unstable();
    want
}

/// Runs of rising candidates, each run's candidates below the last run's (so each is its own
/// run), the run `r`'s keys from `keys(r, j)`.
fn runs(count: u32, len: u32, keys: impl Fn(u32, u32) -> u64) -> Vec<(u64, u32)> {
    (0..count).flat_map(|r| (0..len).map(move |j| (r, j)))
        .map(|(r, j)| (keys(r, j), (count - 1 - r) * 1000 + j)).collect()
}

/// The radix's shortcut skips the candidate bytes when the list is at most 8 rising runs with
/// key ranges apart. Just under (8 runs), just over (9), and two runs whose key ranges touch at
/// one key (they are not apart: that key's pairs must come in candidate order, the later
/// run's first). Every list is past the small-list cut-over.
#[test]
fn the_draw_order_around_the_runs_shortcut_is_the_comparison_sorts() {
    for count in [8, 9] {
        // Disjoint ranges per run; keys repeat within a run.
        let v = runs(count, 40, |r, j| u64::from(r * 10 + j % 3) | 1 << 62);
        let mut got = v.clone();
        sort_pairs(&mut got, &mut Vec::new());
        assert_eq!(got, reference(&v), "{count} rising runs, key ranges apart");
        // Every run's keys the same few values: ranges overlap.
        let v = runs(count, 40, |_, j| u64::from(j % 3));
        let mut got = v.clone();
        sort_pairs(&mut got, &mut Vec::new());
        assert_eq!(got, reference(&v), "{count} rising runs, key ranges shared");
    }
    // Run 0 (candidates 1000..) keys 0..=5, run 1 (candidates 0..) keys 5..=9: key 5 in both.
    let v = runs(2, 150, |r, j| if r == 0 { u64::from(j % 6) } else { 5 + u64::from(j % 5) });
    let mut got = v.clone();
    sort_pairs(&mut got, &mut Vec::new());
    let fives: Vec<u32> = got.iter().filter(|p| p.0 == 5).map(|p| p.1).collect();
    assert!(fives.windows(2).all(|w| w[0] < w[1]), "key 5's candidates rise: {fives:?}");
    assert_eq!(got, reference(&v), "two runs touching at one key");
}

/// The frame's sort keeps its scratch: a longer list after a shorter and the reverse, the
/// output buffer refilled each time as the pass does, never reads stale room.
#[test]
fn the_draw_order_is_right_with_its_room_kept_across_pictures_of_every_length() {
    let mut scratch = vec![(u64::MAX, u32::MAX); 7000];
    let mut out = Vec::new();
    let mut x = 0x2545_F491_4F6C_DD1Du64;
    for (pic, n) in [1000u32, 300, 5000, 257, 2000, 256, 3000, 0, 600].into_iter().enumerate() {
        let v: Vec<(u64, u32)> = (0..n).map(|c| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            // Plant keys and other keys, a few models and levels: many equal keys. Distinct
            // candidates (an odd multiplier is one-to-one), shuffled through all four bytes.
            (if x & 1 == 0 { (x >> 8 & 7) << 1 } else { 1 << 62 | (x >> 20 & 3) << 9 }, c.wrapping_mul(0x9E37_79B1))
        }).collect();
        out.clear();
        out.extend_from_slice(&v);
        sort_pairs(&mut out, &mut scratch);
        assert_eq!(out, reference(&v), "picture {pic}, {n} pairs");
    }
}

/// Through the pass's own ordering: the plant cap (plants kept whole, nearest first) and the
/// keep-nearest cap on the rest reorder the candidates before the sort. The kept set is
/// hand-derived from the distances (all distinct); its order is the comparison sort's.
#[test]
fn the_plant_cap_and_keep_nearest_branches_give_the_comparison_sorts_order() {
    // 400 plants (one candidate each, at even candidates) and 400 others (odd), many equal
    // keys. Distances are permutations of 0..400, so "the n nearest" is "distance below n".
    let plant_dist = |p: u32| (p * 151 % 400) as f32;
    let other_dist = |o: u32| (o * 77 % 400) as f32;
    let plant_key = |p: u32| Cands::pack_plant((p % 3) as usize, (p % 2) as u8);
    let other_key = |o: u32| Cands::pack(((o % 4) as usize, (o % 2) as u8, o % 3 == 0));
    let mut c = Cands::default();
    for i in 0..800u32 {
        let n = i / 2;
        if i % 2 == 0 {
            let src = Src::Grown { inst: n, local: 0, lap: 0, level: (n % 2) as u8, span: [0., 1.] };
            c.push_plant(plant_key(n), src, plant_dist(n), Some(n));
        } else {
            c.push(((n % 4) as usize, (n % 2) as u8, n % 3 == 0), EntryGpu::default(), other_dist(n));
        }
    }
    let (mut near, mut plants, mut out, mut sorting) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    // (max, plant room, plants kept, others kept)
    for (max, room, kept_plants, kept_others) in [(500, 300, 300, 200), (2000, 2000, 400, 400), (600, 600, 400, 200), (500, 300, 300, 200)] {
        c.order_plants_first(max, room, &mut near, &mut plants, &mut out, &mut sorting);
        let mut want: Vec<(u64, u32)> = (0..400u32).filter(|&p| plant_dist(p) < kept_plants as f32).map(|p| (plant_key(p), 2 * p))
            .chain((0..400u32).filter(|&o| other_dist(o) < kept_others as f32).map(|o| (other_key(o), 2 * o + 1)))
            .collect();
        want.sort_unstable();
        assert_eq!(out.len(), kept_plants + kept_others, "max {max}, plant room {room}");
        assert_eq!(out, want, "max {max}, plant room {room}");
    }
}
