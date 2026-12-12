//! FLOOD-TICK-TESTS (independent pass): the stand births merged in place
//! ([`crate::step::insert_sorted_at`], one shift per occupied run) against main's merge into a
//! new list, copied below as the reference (f4795018f, unchanged on main 9733dfabc).
//! The law: the same list, stand for stand (identities included), and the same slots.
#![forbid(unsafe_code)]

use crate::step::insert_sorted_at;
use crate::{FaceLayer, FloraConfig, Site, Species, Stand};

/// Main's `insert_sorted_at` with its flat stand lookup inlined.
fn old_insert_sorted_at(config: &FloraConfig, stands: &mut Vec<Stand>, mut born: Vec<Stand>) -> Vec<usize> {
    if born.len() <= 1 {
        let mut at_all = Vec::with_capacity(born.len());
        for s in born {
            let at = stands.binary_search_by_key(&config.stand_key(&s), |row| config.stand_key(row))
                .expect_err("a birth in a free place");
            stands.insert(at, s);
            at_all.push(at);
        }
        return at_all;
    }
    born.sort_unstable_by_key(|s| config.stand_key(s));
    let old = std::mem::take(stands);
    let mut out = Vec::with_capacity(old.len() + born.len());
    let mut at = Vec::with_capacity(born.len());
    let mut born = born.into_iter().peekable();
    for s in old {
        let key = config.stand_key(&s);
        while let Some(b) = born.next_if(|b| config.stand_key(b) < key) {
            at.push(out.len());
            out.push(b);
        }
        debug_assert!(born.peek().is_none_or(|b| config.stand_key(b) != key));
        out.push(s);
    }
    for b in born {
        at.push(out.len());
        out.push(b);
    }
    *stands = out;
    at
}

const PLACES: [FaceLayer; 3] = [FaceLayer::Plant, FaceLayer::Fungus, FaceLayer::Under];

/// A stand on face `(x, 2, z)` in `place`, its identity `id` (so a swap of two shows).
fn stand(config: &FloraConfig, (x, z, place): (u32, u32, FaceLayer), id: u64) -> Stand {
    let mut s = crate::seeds::newborn_stand(config, Site { x, y: 2, z }, Species::Springturf);
    s.place = place;
    s.id = id;
    s
}

/// `keys` as a sorted stand list (identities 1, 2, ... in key order).
fn list(config: &FloraConfig, keys: &[(u32, u32, FaceLayer)]) -> Vec<Stand> {
    let mut l: Vec<Stand> = keys.iter().map(|&k| stand(config, k, 0)).collect();
    l.sort_by_key(|s| config.stand_key(s));
    for (i, s) in l.iter_mut().enumerate() {
        s.id = 1 + i as u64;
    }
    l
}

/// Births on `keys`, in the order given, identities from 1000.
fn births(config: &FloraConfig, keys: &[(u32, u32, FaceLayer)]) -> Vec<Stand> {
    keys.iter().enumerate().map(|(i, &k)| stand(config, k, 1000 + i as u64)).collect()
}

/// The package's merge and main's on the same list and births: the lists and slots must
/// agree; and, independently of either, the result is sorted by key, holds every stand once,
/// and each reported slot holds its birth.
fn check(what: &str, have: &[(u32, u32, FaceLayer)], born: &[(u32, u32, FaceLayer)]) {
    let config = FloraConfig::default();
    let start = list(&config, have);
    let born = births(&config, born);
    let mut new = crate::StandStore::from(start.clone());
    let new_at = insert_sorted_at(&config, &mut new, born.clone());
    let mut old = start.clone();
    let old_at = old_insert_sorted_at(&config, &mut old, born.clone());
    assert_eq!(new_at, old_at, "{what}: the slots");
    let rows = new.to_vec();
    assert!(rows == old, "{what}: the list\n new {:?}\n old {:?}", ids(&rows), ids(&old));
    assert!(rows.windows(2).all(|p| config.stand_key(&p[0]) < config.stand_key(&p[1])), "{what}: sorted, unique keys");
    assert_eq!(new.len(), start.len() + born.len(), "{what}: every stand once");
    for (k, &i) in new_at.iter().enumerate() {
        assert!(born.iter().any(|b| b.id == new[i].id), "{what}: slot {k} ({i}) holds a birth");
    }
    assert!(new_at.windows(2).all(|p| p[0] < p[1]), "{what}: slots ascending");
}

fn ids(l: &[Stand]) -> Vec<u64> {
    l.iter().map(|s| s.id).collect()
}

fn at(x: u32) -> (u32, u32, FaceLayer) {
    (x, 0, FaceLayer::Plant)
}

/// **Births merged in place are main's merge, at every position**: none; one (the insert
/// path); into an empty list; all before the run; all after it; one into every gap; more
/// births than the run holds, interleaved; births on a face already holding a stand in
/// another place, and several places of one face born at once (the key's second half), each
/// in reversed and shuffled arrival orders.
#[test]
fn births_merge_as_mains_at_the_front_back_every_gap_and_by_place() {
    let run = [at(2), at(4), at(6)];
    check("no births", &run, &[]);
    check("one birth", &run, &[at(5)]);
    check("one birth at the front", &run, &[at(0)]);
    check("into an empty list", &[], &[at(7), at(3), at(5)]);
    check("all before", &run, &[at(1), at(0)]);
    check("all after", &run, &[at(9), at(7), at(8)]);
    check("every gap", &run, &[at(7), at(5), at(3), at(1)]);
    check("more births than the run", &[at(10)], &[at(11), at(3), at(15), at(1), at(12), at(9), at(20)]);
    let face3 = |p| (3, 1, p);
    check("other places of a held face", &[face3(FaceLayer::Fungus), at(9)], &[face3(FaceLayer::Under), face3(FaceLayer::Plant)]);
    check("all places of one face", &[at(1), at(9)], &[face3(FaceLayer::Under), face3(FaceLayer::Fungus), face3(FaceLayer::Plant)]);
    check("across rows", &[(5, 0, FaceLayer::Plant), (0, 2, FaceLayer::Plant)], &[(9, 1, FaceLayer::Under), (0, 1, FaceLayer::Plant), (6, 0, FaceLayer::Fungus), (0, 3, FaceLayer::Plant)]);
}

/// **A bounded sweep of the same law**: 400 random lists over 6 × 3 faces' three places,
/// random disjoint births (0 to 12) in random arrival order. The seed of a failing case is
/// in its message.
#[test]
fn births_merge_as_mains_over_random_lists() {
    let mut state = 0x5EED_u64;
    let mut next = move || {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    let keys: Vec<(u32, u32, FaceLayer)> = (0..3).flat_map(|z| (0..6).flat_map(move |x| PLACES.map(|p| (x, z, p)))).collect();
    for case in 0..400 {
        let (mut have, mut born) = (Vec::new(), Vec::new());
        for &k in &keys {
            match next() % 5 {
                0 | 1 => have.push(k),
                2 if born.len() < 12 => born.push(k),
                _ => {}
            }
        }
        // Arrival order: a random permutation.
        for i in (1..born.len()).rev() {
            born.swap(i, (next() % (i as u64 + 1)) as usize);
        }
        check(&format!("case {case}"), &have, &born);
    }
}
